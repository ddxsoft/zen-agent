#[path = "support/retry_history.rs"]
mod retry_history;

use anyhow::Result;
use async_trait::async_trait;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex, MutexGuard,
};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_adapters::{
    CredentialDefinition, FeishuHttpResponse, FeishuOutboundTransport, FilesystemSkillCatalog,
    LocalCredentialPool, ScriptedFeishuHttpClient, SqliteRuntimeStateStore,
    StaticFeishuOutboundSecretResolver, StubChatModel,
};
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, ChatModelStreamEvent,
    CompactionCheckpointRecord, CompressionLayer, ContextPlanningRolloutOverride,
    ContextReductionPolicy, ContextReductionPolicyOverride, ContextSignalEmittedPayload,
    CredentialKind, CredentialReference, CredentialScope, ExternalSourceId, ExternalSourceKind,
    ExternalSourceTrustPolicy, ExternalSourceTrustPolicyId, ExternalSourceTrustReadinessState,
    FeishuCallbackEventMode, FeishuCallbackEvidence, FeishuCallbackHandlerDisposition,
    FeishuChannelCheckEvidence, FeishuChannelConfig, FeishuChannelConfigId,
    FeishuChannelReadinessState, FeishuChannelReasonCode, FrontierRuntimeMode, HookActionKind,
    HookDefinition, HookDryRunMode, HookId, HookLifecycleEvent, HookName, HookSourceKind,
    HookState, HookTrustState, LlmCompactionAttemptRecord, LlmCompactionAttemptState,
    LlmCompactionBreakerReason, LlmCompactionBreakerRecord, LlmCompactionBreakerState,
    LlmCompactionMode, LlmCompactionPolicy, ManagedRuntimeConfig, ManagedRuntimeKind,
    ManagedRuntimeReasonCode, MemoryArchivistMode, MemoryArchivistTrigger, MemoryDepositionKind,
    MemoryDepositionPolicy, MemoryImportanceSignal, MemoryImportanceTag, MemoryRecallAdapterPath,
    MemoryRecallDiagnostics, MemoryRecallOutcome, MemoryRecallQuery, MemoryRecallReason,
    MemoryRecallResult, MemoryRecord, MemoryScope, MemoryVectorCandidate, ModelMessage,
    ModelToolCall, RuntimeBootstrapEvidence, RuntimeEventKind, RuntimeResolutionEvidence,
    RuntimeResolutionSource, RuntimeResolutionState, RuntimeSideEffectMode, SecretInjectionMode,
    SessionId, SessionLifecycleState, SessionRecord, SourceDiagnosticsVisibility, SourceTransport,
    TaskGraphPropagationPolicy, TaskLifecycleState, ToolPermissionLevel, TrustApprovalRequirement,
};
use zen_agent_ports::{
    ChannelStorePort, ChatModelCapabilityMetadata, ChatModelPort, ChatModelStream,
    ContextProjectionStorePort, ExternalSourceTrustPolicyStorePort,
    FeishuCallbackVerificationRequest, FeishuCallbackVerificationResult,
    FeishuCallbackVerifierPort, HookAuditEventQuery, HookEligibilityRequest,
    HookLifecycleObservationRequest, HookLifecycleObservationSnapshot, HookLifecycleObserverPort,
    HookRegistryPort, RuntimeResolveRequest, RuntimeResolverPort, SessionStorePort,
    StewardshipStorePort,
};

#[tokio::test]
async fn context_planning_shadow_diagnostics_expose_only_bounded_summary() -> Result<()> {
    let mut policy = zen_agent_domain::ContextBudgetPolicy::legacy_default();
    policy.global_context_planner_shadow_enabled = true;
    let reduction_policy = ContextReductionPolicy {
        global_context_planner_enabled: false,
        global_context_planner_shadow_enabled: false,
        composable_reduction_pipeline_enabled: false,
        ..ContextReductionPolicy::default()
    };
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_context_budget_policy(policy)
        .with_context_reduction_policy(reduction_policy)
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    let candidate_content_sentinel = "m2-shadow-candidate-content-must-not-leak";

    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            candidate_content_sentinel.to_owned(),
        )
        .await?;
    let diagnostics = service
        .session()
        .inspect_session(started.session_id, 0, 100)
        .await?;
    let model_call_payloads = diagnostics
        .runtime_events
        .iter()
        .filter(|event| event.event_kind == "ModelCallStarted")
        .map(|event| event.payload_json.as_str())
        .collect::<Vec<_>>();

    assert!(model_call_payloads
        .iter()
        .any(|payload| payload.contains("global_planner_shadow_state")));
    assert!(model_call_payloads
        .iter()
        .any(|payload| payload.contains("planned_")));
    assert!(model_call_payloads
        .iter()
        .all(|payload| !payload.contains(candidate_content_sentinel)));
    assert_eq!(
        diagnostics.context_request_source.as_deref(),
        Some("shadow")
    );
    assert_eq!(
        diagnostics.context_policy_source.as_deref(),
        Some("release_default")
    );
    assert!(diagnostics
        .global_planner_selected_candidate_count
        .is_some_and(|count| count > 0));
    assert!(diagnostics
        .global_planner_planning_latency_micros
        .is_some_and(|micros| micros > 0));
    let bounded = format!(
        "{:?}{:?}{:?}{:?}{:?}{:?}",
        diagnostics.context_request_source,
        diagnostics.context_policy_source,
        diagnostics.context_policy_normalization_reason,
        diagnostics.global_planner_selected_candidate_count,
        diagnostics.global_planner_dropped_candidate_count,
        diagnostics.global_planner_planning_latency_micros,
    );
    for forbidden in [
        candidate_content_sentinel,
        "api_key",
        "authorization",
        "provider_response",
    ] {
        assert!(!bounded.to_lowercase().contains(&forbidden.to_lowercase()));
    }
    Ok(())
}

#[tokio::test]
async fn planning_policy_normalization_reports_raw_and_resolved_without_storage_mutation(
) -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    let raw_override = ContextReductionPolicyOverride {
        planning: Some(ContextPlanningRolloutOverride {
            planner_enabled: Some(false),
            shadow_enabled: Some(false),
            pipeline_enabled: Some(true),
        }),
        ..Default::default()
    };
    service
        .upsert_workspace_reduction_policy_override_for_test(
            started.workspace_id.clone(),
            raw_override.clone(),
        )
        .await?;

    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "planning-policy-secret api_key authorization tool arguments provider response"
                .to_owned(),
        )
        .await?;
    let diagnostics = service
        .session()
        .inspect_session(started.session_id, 0, 100)
        .await?;
    let stored = service
        .get_workspace_reduction_policy_override_for_test(&started.workspace_id)
        .await?
        .expect("workspace override remains stored");

    assert_eq!(
        diagnostics.context_request_source.as_deref(),
        Some("legacy")
    );
    assert_eq!(
        diagnostics.context_policy_source.as_deref(),
        Some("workspace_override")
    );
    assert_eq!(
        diagnostics.context_policy_normalization_reason.as_deref(),
        Some("pipeline_requires_planner")
    );
    assert_eq!(stored.override_policy, raw_override);
    let bounded = format!(
        "{:?}{:?}{:?}",
        diagnostics.context_request_source,
        diagnostics.context_policy_source,
        diagnostics.context_policy_normalization_reason,
    )
    .to_lowercase();
    for forbidden in [
        "planning-policy-secret",
        "tool arguments",
        "api_key",
        "authorization",
        "provider response",
    ] {
        assert!(!bounded.contains(forbidden));
    }
    Ok(())
}

use zen_agent_app::{
    build_basic_readiness_snapshot_for_test, BasicReadinessInput, ReadinessCheckSnapshot,
};

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn env_lock() -> MutexGuard<'static, ()> {
    ENV_LOCK.lock().expect("env lock poisoned")
}

#[test]
fn readiness_snapshot_builder_aggregates_basic_ready_state() -> anyhow::Result<()> {
    let snapshot = build_basic_readiness_snapshot_for_test(BasicReadinessInput {
        workspace_id: "default".to_owned(),
        session_id: None,
        session_found: None,
    })?;

    let first_check: &ReadinessCheckSnapshot = &snapshot.checks[0];

    assert_eq!(snapshot.workspace_id, "default");
    assert_eq!(snapshot.session_id, None);
    assert_eq!(snapshot.overall_state, "ready");
    assert_eq!(snapshot.side_effects, "none");
    assert_eq!(snapshot.summary.ready_count, 1);
    assert_eq!(snapshot.summary.warning_count, 0);
    assert_eq!(snapshot.summary.blocked_count, 0);
    assert_eq!(first_check.check_id, "foundation.snapshot");
    assert_eq!(first_check.category, "diagnostics");
    assert_eq!(first_check.state, "ready");
    assert_eq!(first_check.reason_code, "readiness.foundation.ready");
    Ok(())
}

#[tokio::test]
async fn context_stats_snapshot_reflects_last_reduction() -> Result<()> {
    let mut reduction = ContextReductionPolicy::default();
    reduction.new_reduction_stages_enabled = true;
    reduction.microcompact_enabled = true;
    reduction.deterministic_autocompact_enabled = true;
    reduction.compaction_trigger_percent = 1;

    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_context_reduction_policy(reduction)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    let raw_prompt_sentinel = "m4-context-stats-raw-prompt-sentinel";

    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            format!(
                "{raw_prompt_sentinel} repeated_tool_noise diagnostic diagnostic {}",
                "context pressure filler ".repeat(64)
            ),
        )
        .await?;

    let events = service
        .session()
        .list_runtime_events_after(started.session_id.clone(), 1)
        .await?;
    let latest_context = events
        .iter()
        .rev()
        .find(|event| event.event_kind == RuntimeEventKind::ContextSignalEmitted.as_str())
        .and_then(|event| {
            serde_json::from_str::<ContextSignalEmittedPayload>(&event.payload_json).ok()
        })
        .expect("context signal emitted");

    let diagnostics = service
        .session()
        .inspect_session(started.session_id, 0, 100)
        .await?;
    let stats = diagnostics.context_stats.expect("context stats snapshot");

    assert!(stats.utilization_pct <= 100);
    assert_eq!(stats.pressure_source, latest_context.pressure_source);
    assert!(!stats.compaction_disabled);
    assert_eq!(stats.consecutive_compaction_failures, 0);
    assert_eq!(
        stats.last_reduction_outcome,
        latest_context.reduction_outcome
    );
    assert_eq!(stats.last_reduction_stage, latest_context.reduction_stage);
    assert_eq!(
        stats.last_reduction_bytes_freed,
        latest_context.reduction_bytes_freed
    );
    assert_eq!(stats.invocation, latest_context.reduction_invocation);
    assert!(matches!(
        stats.invocation.as_str(),
        "submit_prompt" | "tool_loop_recheck"
    ));
    assert!(!format!("{stats:?}").contains(raw_prompt_sentinel));
    Ok(())
}

#[tokio::test]
async fn context_stats_includes_effective_units_before_and_after() -> Result<()> {
    let mut reduction = ContextReductionPolicy::default();
    reduction.new_reduction_stages_enabled = true;
    reduction.microcompact_enabled = true;
    reduction.deterministic_autocompact_enabled = true;
    reduction.compaction_trigger_percent = 1;

    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_context_reduction_policy(reduction)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    let raw_prompt_sentinel = "v0-10-3-m4-effective-units-raw-prompt-sentinel";

    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            format!(
                "{raw_prompt_sentinel} repeated_tool_noise diagnostic diagnostic {}",
                "same turn reduction effective units ".repeat(96)
            ),
        )
        .await?;

    let diagnostics = service
        .session()
        .inspect_session(started.session_id, 0, 100)
        .await?;
    let stats = diagnostics.context_stats.expect("context stats snapshot");

    assert!(stats.effective_units_before.is_some());
    assert!(stats.effective_units_after.is_some());
    assert!(stats.effective_units_after <= stats.effective_units_before);
    assert!(!stats.reduction_apply_mode.is_empty());
    assert_ne!(stats.reduction_apply_mode, "unknown");
    assert!(!format!("{stats:?}").contains(raw_prompt_sentinel));
    Ok(())
}

#[tokio::test]
async fn context_stats_snapshot_omits_raw_payloads_and_preserves_default_off_policy() -> Result<()>
{
    let default_policy = ContextReductionPolicy::default();
    assert!(!default_policy.new_reduction_stages_enabled);
    assert!(!default_policy.microcompact_enabled);
    assert!(!default_policy.deterministic_autocompact_enabled);
    assert!(!default_policy.tool_llm_summarizer_enabled);
    assert!(!default_policy.transcript_llm_autocompact_enabled);

    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    let raw_prompt_sentinel = "m4-context-stats-default-off-raw-prompt-sentinel";

    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            format!(
                "{raw_prompt_sentinel} {}",
                "context stats redaction ".repeat(16)
            ),
        )
        .await?;

    let diagnostics = service
        .session()
        .inspect_session(started.session_id, 0, 100)
        .await?;
    let stats = diagnostics.context_stats.expect("context stats snapshot");

    assert!(!matches!(
        stats.last_reduction_stage.as_str(),
        "microcompact" | "deterministic_autocompact" | "replay_sequence_guard"
    ));
    assert_eq!(stats.invocation, "submit_prompt");
    assert!(!format!("{stats:?}").contains(raw_prompt_sentinel));
    Ok(())
}

#[tokio::test]
async fn workspace_reduction_metrics_samples_submit_prompt_and_tool_loop_without_raw_payloads(
) -> Result<()> {
    let chat_model = LongToolLoopCanaryModel::new(1, 300);
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app_with_chat_model(chat_model)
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

    let raw_sentinel = "m3-raw-payload-must-not-appear";
    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            format!("{raw_sentinel} {}", "noise ".repeat(400)),
        )
        .await?;

    let rollups = service
        .diagnostics()
        .inspect_workspace_reduction_metrics_for_test(started.workspace_id.clone(), 0, i64::MAX)
        .await?;

    assert!(rollups.iter().any(|rollup| {
        rollup.comparability_key.invocation_kind
            == zen_agent_domain::ReductionInvocationKind::SubmitPrompt
    }));
    assert!(rollups.iter().any(|rollup| {
        rollup.comparability_key.invocation_kind
            == zen_agent_domain::ReductionInvocationKind::ToolLoopRecheck
    }));
    assert!(!format!("{rollups:?}").contains(raw_sentinel));
    assert!(rollups.iter().all(|rollup| rollup.insufficient_data));
    Ok(())
}

#[tokio::test]
async fn workspace_reduction_metrics_marks_insufficient_data_below_sample_size() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let key = zen_agent_domain::ReductionMetricsComparabilityKey {
        workspace_id: started.workspace_id.clone(),
        policy_digest: "sha256:test".to_owned(),
        policy_source: zen_agent_domain::ContextPolicySource::WorkspaceOverride,
        provider: "test".to_owned(),
        model: "model".to_owned(),
        effective_max_context_units: 8_000,
        invocation_kind: zen_agent_domain::ReductionInvocationKind::SubmitPrompt,
        sample_schema_revision: 1,
    };
    service
        .append_reduction_metric_sample_for_test(sample_metric_for_app(&key, 1))
        .await?;

    let rollups = service
        .diagnostics()
        .inspect_workspace_reduction_metrics_for_test(started.workspace_id, 0, 60)
        .await?;

    let rollup = rollups
        .iter()
        .find(|item| item.comparability_key == key)
        .expect("seeded rollup");
    assert_eq!(rollup.eligible_invocation_count, 1);
    assert!(rollup.insufficient_data);
    assert_eq!(
        rollup.insufficient_data_reason.as_deref(),
        Some("eligible_count_below_50")
    );
    Ok(())
}

#[tokio::test]
async fn workspace_llm_canary_metrics_are_service_owned_and_sanitized() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    assert!(service
        .get_workspace_reduction_policy_override_for_test(&started.workspace_id)
        .await?
        .is_none());

    let key = zen_agent_domain::ReductionMetricsComparabilityKey {
        workspace_id: started.workspace_id.clone(),
        policy_digest: "sha256:llm-canary".to_owned(),
        policy_source: zen_agent_domain::ContextPolicySource::WorkspaceOverride,
        provider: "test".to_owned(),
        model: "model".to_owned(),
        effective_max_context_units: 8_000,
        invocation_kind: zen_agent_domain::ReductionInvocationKind::SubmitPrompt,
        sample_schema_revision: 1,
    };
    for index in 0..50 {
        let (stage, degraded_reason) = match index {
            0..=1 => (
                zen_agent_domain::CONTEXT_REDUCTION_STAGE_TRANSCRIPT_LLM_AUTOCOMPACT,
                Some(zen_agent_domain::CONTEXT_REDUCTION_DEGRADED_LLM_BREAKER_OPEN),
            ),
            2..=4 => (
                zen_agent_domain::CONTEXT_REDUCTION_STAGE_TRANSCRIPT_LLM_AUTOCOMPACT,
                Some(zen_agent_domain::CONTEXT_REDUCTION_DEGRADED_LLM_VALIDATION_FAILED),
            ),
            5 => (
                zen_agent_domain::CONTEXT_REDUCTION_STAGE_TRANSCRIPT_LLM_AUTOCOMPACT,
                Some(zen_agent_domain::CONTEXT_REDUCTION_DEGRADED_LLM_PROVIDER_TIMEOUT),
            ),
            6..=24 => (
                zen_agent_domain::CONTEXT_REDUCTION_STAGE_TRANSCRIPT_LLM_AUTOCOMPACT,
                None,
            ),
            _ => ("tool_llm_summarizer", None),
        };
        service
            .append_reduction_metric_sample_for_test(llm_metric_for_app(
                &key,
                index,
                stage,
                degraded_reason,
            ))
            .await?;
    }

    let rollups = service
        .diagnostics()
        .inspect_workspace_reduction_metrics_for_test(started.workspace_id.clone(), 0, 60)
        .await?;
    let rollup = rollups
        .iter()
        .find(|item| item.comparability_key == key)
        .expect("seeded llm rollup");
    assert_eq!(rollup.llm_attempt_count, 50);
    assert_eq!(rollup.llm_breaker_open_count, 2);
    assert_eq!(rollup.llm_validation_failure_count, 3);
    assert_eq!(rollup.llm_provider_timeout_count, 1);
    assert!(!rollup.insufficient_data);

    let raw_sentinel = "raw transcript summarizer prompt provider payload sk-test";
    let debug = format!("{rollups:?}");
    assert!(!debug.contains(raw_sentinel));
    assert!(!debug.contains("raw transcript"));
    assert!(!debug.contains("summarizer prompt"));
    assert!(!debug.contains("provider payload"));
    assert!(!debug.contains("sk-"));
    assert!(service
        .get_workspace_reduction_policy_override_for_test(&started.workspace_id)
        .await?
        .is_none());
    Ok(())
}

#[tokio::test]
async fn canary_promotion_assessment_records_pass_from_workspace_rollups() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    let baseline_key = canary_assessment_key(
        &started.workspace_id,
        "sha256:baseline",
        zen_agent_domain::ContextPolicySource::ReleaseDefault,
    );
    let canary_key = canary_assessment_key(
        &started.workspace_id,
        "sha256:canary",
        zen_agent_domain::ContextPolicySource::WorkspaceOverride,
    );
    for index in 0..50 {
        service
            .append_reduction_metric_sample_for_test(canary_assessment_sample(
                &baseline_key,
                index,
                8_000,
            ))
            .await?;
        service
            .append_reduction_metric_sample_for_test(canary_assessment_sample(
                &canary_key,
                index + 100,
                7_400,
            ))
            .await?;
    }

    let record = service
        .diagnostics()
        .record_canary_promotion_assessment(zen_agent_domain::CanaryPromotionAssessmentInput {
            workspace_id: started.workspace_id.clone(),
            baseline_key,
            canary_key,
            baseline_window: zen_agent_domain::ReductionMetricsWindow {
                start_unix_secs: 0,
                end_unix_secs: 50,
            },
            canary_window: zen_agent_domain::ReductionMetricsWindow {
                start_unix_secs: 100,
                end_unix_secs: 150,
            },
            rollback_owner: "ops@example".to_owned(),
            operator_note: Some("manual canary assessment".to_owned()),
            intent: zen_agent_domain::CanaryPromotionAssessmentIntent::Assess,
        })
        .await?;

    assert_eq!(record.slo_verdict, zen_agent_domain::CanarySloVerdict::Pass);
    assert_eq!(record.pressure_improvement_x100, Some(6));
    let listed = service
        .diagnostics()
        .list_canary_promotion_assessments(started.workspace_id, 10)
        .await?;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].record_id, record.record_id);
    Ok(())
}

#[tokio::test]
async fn canary_promotion_assessment_marks_incomparable_windows_insufficient_data() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    let baseline_key = canary_assessment_key(
        &started.workspace_id,
        "sha256:baseline",
        zen_agent_domain::ContextPolicySource::ReleaseDefault,
    );
    let mut canary_key = canary_assessment_key(
        &started.workspace_id,
        "sha256:canary",
        zen_agent_domain::ContextPolicySource::WorkspaceOverride,
    );
    canary_key.model = "different-model".to_owned();
    for index in 0..50 {
        service
            .append_reduction_metric_sample_for_test(canary_assessment_sample(
                &baseline_key,
                index,
                8_000,
            ))
            .await?;
        service
            .append_reduction_metric_sample_for_test(canary_assessment_sample(
                &canary_key,
                index + 100,
                7_400,
            ))
            .await?;
    }

    let record = service
        .diagnostics()
        .record_canary_promotion_assessment(zen_agent_domain::CanaryPromotionAssessmentInput {
            workspace_id: started.workspace_id,
            baseline_key,
            canary_key,
            baseline_window: zen_agent_domain::ReductionMetricsWindow {
                start_unix_secs: 0,
                end_unix_secs: 50,
            },
            canary_window: zen_agent_domain::ReductionMetricsWindow {
                start_unix_secs: 100,
                end_unix_secs: 150,
            },
            rollback_owner: "ops@example".to_owned(),
            operator_note: None,
            intent: zen_agent_domain::CanaryPromotionAssessmentIntent::Assess,
        })
        .await?;

    assert_eq!(
        record.slo_verdict,
        zen_agent_domain::CanarySloVerdict::InsufficientData
    );
    assert_eq!(
        record.insufficient_data_reason.as_deref(),
        Some("model_mismatch")
    );
    Ok(())
}

#[tokio::test]
async fn canary_promotion_assessment_does_not_mutate_workspace_override() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    service
        .upsert_workspace_reduction_policy_override_for_test(
            started.workspace_id.clone(),
            zen_agent_domain::ContextReductionPolicyOverride {
                new_reduction_stages_enabled: Some(true),
                microcompact_enabled: Some(true),
                deterministic_autocompact_enabled: Some(true),
                compaction_trigger_percent: Some(60),
                hard_limit_percent: Some(90),
                max_consecutive_compaction_failures: Some(3),
                ..Default::default()
            },
        )
        .await?;
    let before = service
        .get_workspace_reduction_policy_override_for_test(&started.workspace_id)
        .await?
        .expect("override before assessment");
    let baseline_key = canary_assessment_key(
        &started.workspace_id,
        "sha256:baseline",
        zen_agent_domain::ContextPolicySource::ReleaseDefault,
    );
    let canary_key = canary_assessment_key(
        &started.workspace_id,
        "sha256:canary",
        zen_agent_domain::ContextPolicySource::WorkspaceOverride,
    );

    service
        .diagnostics()
        .record_canary_promotion_assessment(zen_agent_domain::CanaryPromotionAssessmentInput {
            workspace_id: started.workspace_id.clone(),
            baseline_key,
            canary_key,
            baseline_window: zen_agent_domain::ReductionMetricsWindow {
                start_unix_secs: 0,
                end_unix_secs: 50,
            },
            canary_window: zen_agent_domain::ReductionMetricsWindow {
                start_unix_secs: 100,
                end_unix_secs: 150,
            },
            rollback_owner: "ops@example".to_owned(),
            operator_note: Some("stop before rollout widening".to_owned()),
            intent: zen_agent_domain::CanaryPromotionAssessmentIntent::Stopped,
        })
        .await?;

    let after = service
        .get_workspace_reduction_policy_override_for_test(&started.workspace_id)
        .await?
        .expect("override after assessment");
    assert_eq!(after.override_policy, before.override_policy);
    assert_eq!(after.policy_digest, before.policy_digest);
    Ok(())
}

#[tokio::test]
async fn memory_deposition_and_recall_tool_diagnostics_are_service_owned() -> Result<()> {
    let policy = MemoryDepositionPolicy {
        enabled: true,
        archivist_mode: MemoryArchivistMode::Deterministic,
        archivist_trigger: MemoryArchivistTrigger::ExplicitOnly,
        auto_accept_kinds: vec![MemoryDepositionKind::Decision],
        ..MemoryDepositionPolicy::default()
    };
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_memory_deposition_policy(policy)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    service
        .memory()
        .run_memory_archivist_with_source_for_test(
            started.workspace_id.clone(),
            "Decision: use concise plans secret=raw-diagnostic-secret".to_owned(),
        )
        .await?;

    let waiting = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            r#"tool:memory.recall_on_demand {"query_text":"concise plans","scopes":["WORKSPACE"],"limit":5,"min_score":1,"char_budget":2048}"#
                .to_owned(),
        )
        .await?;
    service
        .task()
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "approve".to_owned(),
            "diagnostics test".to_owned(),
        )
        .await?;

    let diagnostics = service
        .session()
        .inspect_session(started.session_id, 0, 100)
        .await?;
    let deposition = diagnostics
        .memory_deposition
        .as_ref()
        .expect("memory deposition diagnostics");
    assert!(deposition.policy_enabled);
    assert_eq!(deposition.archivist_mode, "deterministic");
    assert_eq!(deposition.archivist_trigger, "explicit_only");
    assert_eq!(deposition.latest_run_trigger.as_deref(), Some("explicit"));
    assert_eq!(deposition.latest_run_source_sequence_start, Some(1));
    assert_eq!(deposition.latest_run_source_sequence_end, Some(1));
    assert_eq!(deposition.proposed_count, 1);
    assert_eq!(deposition.skipped_count, 0);
    assert_eq!(deposition.accepted_count, 1);
    assert_eq!(deposition.degraded_count, 0);
    assert_eq!(deposition.duplicate_count, 0);
    assert_eq!(
        deposition.latest_candidate_kind.as_deref(),
        Some("decision")
    );
    assert_eq!(
        deposition.latest_candidate_state.as_deref(),
        Some("accepted")
    );
    assert_eq!(deposition.latest_skip_reason, None);
    assert_eq!(deposition.latest_degraded_reason, None);
    assert_eq!(deposition.latest_confidence_label.as_deref(), Some("high"));
    assert_eq!(deposition.accepted_write_count, 1);
    assert_eq!(
        deposition.accepted_write_sanitization_posture,
        "sanitized_metadata_only"
    );
    assert!(deposition
        .confidence_vs_recall_score_note
        .contains("separate"));

    let recall = diagnostics
        .memory_recall_tool
        .as_ref()
        .expect("memory recall tool diagnostics");
    assert_eq!(recall.state, "ok");
    assert_eq!(recall.reason, "matched");
    assert_eq!(recall.citation_count, 1);
    assert_eq!(recall.adapter_path, "model_projection");
    assert_eq!(recall.selected_count, recall.citation_count);
    assert!(recall.summary.is_none());
    assert!(recall.top_result_breakdown.is_none());

    let rendered = format!("{diagnostics:?}");
    assert!(!rendered.contains("Decision: use concise plans"));
    assert!(!rendered.contains("raw-diagnostic-secret"));
    assert!(!rendered.contains("provider response"));
    let completed = diagnostics
        .runtime_events
        .iter()
        .find(|event| {
            event.event_kind == "ToolCallCompleted"
                && event.payload_json.contains("memory.recall_on_demand")
        })
        .expect("recall completion");
    let payload: zen_agent_domain::ToolCallCompletedPayload =
        serde_json::from_str(&completed.payload_json)?;
    assert_eq!(payload.output_json, "{}");
    assert!(payload.output_projection_json.is_none());
    let page = service
        .session()
        .inspect_session(
            diagnostics.session.session_id.clone(),
            completed.sequence_no,
            100,
        )
        .await?;
    assert!(page
        .runtime_events
        .iter()
        .any(|event| event.event_kind == "AssistantTurnCompleted"));
    assert!(!format!("{page:?}").contains("Decision: use concise plans"));
    let original = service
        .session()
        .list_runtime_events_after(diagnostics.session.session_id.clone(), 0)
        .await?;
    assert!(original.iter().any(|event| {
        event.sequence_no == completed.sequence_no
            && event.payload_json.contains("Decision: use concise plans")
    }));
    Ok(())
}

#[tokio::test]
async fn deposition_hygiene_explains_duplicate_window_and_zero_accepted_runs() -> Result<()> {
    let policy = MemoryDepositionPolicy {
        enabled: true,
        archivist_mode: MemoryArchivistMode::Deterministic,
        archivist_trigger: MemoryArchivistTrigger::ExplicitOnly,
        duplicate_window: 2,
        ..MemoryDepositionPolicy::default()
    };
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_memory_deposition_policy(policy)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    for _ in 0..3 {
        service
            .memory()
            .run_memory_archivist_with_source_for_test(
                started.workspace_id.clone(),
                "Decision: use metadata-only deposition hygiene.".to_owned(),
            )
            .await?;
    }

    let diagnostics = service
        .session()
        .inspect_session(started.session_id, 0, 100)
        .await?;
    let hygiene = &diagnostics
        .memory_deposition
        .as_ref()
        .expect("deposition diagnostics")
        .hygiene;
    assert_eq!(hygiene.run_retention_limit, 100);
    assert_eq!(hygiene.candidate_retention_limit, 100);
    assert_eq!(hygiene.duplicate_window, 2);
    assert_eq!(hygiene.observed_run_count, 3);
    assert!(hygiene.observed_candidate_count >= 1);
    assert!(hygiene.duplicate_count >= 2);
    assert_eq!(
        hygiene.latest_duplicate_reason.as_deref(),
        Some("duplicate")
    );
    assert_eq!(hygiene.accepted_count, 0);
    assert_eq!(hygiene.accepted_sanitized_count, 0);
    assert_eq!(hygiene.zero_accepted_run_streak, 3);
    assert!(hygiene
        .misconfiguration_hints
        .iter()
        .any(|hint| hint == "enabled_zero_accepted_runs"));
    assert!(!format!("{hygiene:?}").contains("metadata-only deposition hygiene"));
    Ok(())
}

#[tokio::test]
async fn memory_quality_rollup_from_synthetic_events_is_workspace_owned() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_memory_deposition_policy(MemoryDepositionPolicy {
            enabled: true,
            archivist_mode: MemoryArchivistMode::Deterministic,
            auto_accept_kinds: vec![MemoryDepositionKind::Decision],
            ..MemoryDepositionPolicy::default()
        })
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    let submitted = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            r#"tool:memory.recall_on_demand {"query_text":"missing phrase","scopes":["WORKSPACE"],"limit":5,"min_score":1,"char_budget":2048}"#
                .to_owned(),
        )
        .await?;
    if let Some(approval_request_id) = submitted.approval_request_id {
        service
            .task()
            .respond_approval(
                approval_request_id,
                "approve".to_owned(),
                "quality rollup test".to_owned(),
            )
            .await?;
    }

    let quality = service
        .memory()
        .inspect_memory_quality(&started.workspace_id)
        .await?;

    assert_eq!(quality.workspace_id, started.workspace_id);
    assert_eq!(quality.active_window_days, 7);
    assert_eq!(quality.archive_window_days, 30);
    assert!(quality.on_demand_recall_turn_count >= 1);
    assert!(quality.paraphrase_miss_proxy_rate >= 0.0);
    assert!(quality
        .advisory_notes
        .iter()
        .any(|note| note.contains("proxy")));
    assert_eq!(quality.vector_candidate_readiness.as_str(), "insufficient");
    Ok(())
}

#[tokio::test]
async fn memory_quality_rollup_failure_returns_degraded_snapshot() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_faulty_memory_quality_rollup()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let quality = service
        .memory()
        .inspect_memory_quality(&started.workspace_id)
        .await?;

    assert_eq!(quality.workspace_id, started.workspace_id);
    assert_eq!(quality.vector_candidate_readiness.as_str(), "insufficient");
    assert!(quality
        .degraded_reason
        .as_deref()
        .is_some_and(|reason| reason.contains("memory_quality_rollup_failed")));
    Ok(())
}

#[test]
fn memory_quality_vector_readiness_is_advisory_only() -> Result<()> {
    let insufficient = zen_agent_app::memory_quality_snapshot_for_readiness_test(
        49, 100, 0.20, 0.25, 0.20, 0.20, 1,
    )?;
    assert_eq!(
        insufficient.vector_candidate_readiness.as_str(),
        "insufficient"
    );

    let observe = zen_agent_app::memory_quality_snapshot_for_readiness_test(
        60, 100, 0.20, 0.25, 0.05, 0.05, 1,
    )?;
    assert_eq!(observe.vector_candidate_readiness.as_str(), "observe");

    let candidate = zen_agent_app::memory_quality_snapshot_for_readiness_test(
        60, 100, 0.20, 0.25, 0.20, 0.20, 1,
    )?;
    assert_eq!(
        candidate.vector_candidate_readiness.as_str(),
        "candidate_ready"
    );

    let app_sources = include_str!("../src/app/services/memory.rs");
    assert!(!app_sources.contains("embedding"));
    assert!(!app_sources.contains("vector_schema"));
    assert!(!app_sources.contains("query_vector"));
    assert!(!app_sources.contains("vector_candidates"));
    Ok(())
}

#[test]
fn m3_diagnostics_sources_do_not_introduce_non_goal_recall_or_policy_tuning() {
    let sources = [
        include_str!("../src/app/services/diagnostics.rs"),
        include_str!("../src/app/services/turn.rs"),
        include_str!("../src/session/context_service.rs"),
        include_str!("../src/session/workflow/prompt_execution.rs"),
    ]
    .join("\n");

    for forbidden in [
        "raw_prompt",
        "raw_memory",
        "raw_embedding",
        "embedding_vector",
        "query_vector",
        "provider_response",
        "provider_prompt",
        "auto_tune",
        "autotune",
        "graph_recall",
        "memory_tree",
    ] {
        assert!(!sources.contains(forbidden), "forbidden={forbidden}");
    }
}

#[test]
fn hybrid_recall_planner_preserves_fts_when_gate_denied_and_combines_when_allowed() -> Result<()> {
    let now = OffsetDateTime::UNIX_EPOCH;
    let fts_memory = MemoryRecord::new_workspace(
        "default".to_owned(),
        "FTS release".to_owned(),
        "release plan from fts".to_owned(),
        now,
    );
    let vector_memory = MemoryRecord::new_workspace(
        "default".to_owned(),
        "Vector release".to_owned(),
        "semantic release plan".to_owned(),
        now,
    );
    let fts_outcome = MemoryRecallOutcome {
        results: vec![MemoryRecallResult {
            record: fts_memory.clone(),
            score: 42,
            reason: MemoryRecallReason::ContentTermMatch,
            matched_terms: vec!["release".to_owned()],
            degraded_reason: None,
            score_breakdown: None,
        }],
        diagnostics: MemoryRecallDiagnostics {
            active_channels: Vec::new(),
            execution_status: None,
            adapter_path: MemoryRecallAdapterPath::Fts,
            candidate_count: 1,
            scored_count: 1,
            post_min_score_count: 1,
            selected_count: 1,
            zero_match_bucket: None,
            degraded_reason: None,
        },
    };
    let denied = zen_agent_app::HybridRecallGateDecision {
        allowed: false,
        adapter_path_when_degraded: Some(MemoryRecallAdapterPath::VectorDegradedToFts),
        degraded_reason: Some(zen_agent_domain::MemoryRecallDegradedReason::VectorReadinessNotMet),
        evidence_ref: None,
        readiness_state: "observe".to_owned(),
        policy_state: "enabled".to_owned(),
        privacy_state: "allowed".to_owned(),
        index_state: "available".to_owned(),
    };
    let query = MemoryRecallQuery {
        owner_id: zen_agent_domain::UserId::local_single_user(),
        workspace_id: "default".to_owned(),
        session_id: None,
        scopes: vec![MemoryScope::Workspace],
        external_scope: None,
        prompt: "release plan".to_owned(),
        limit: 4,
        char_budget: 1024,
        min_score: Some(1),
        now,
    };

    let denied_output = zen_agent_app::plan_hybrid_memory_recall_for_test(
        zen_agent_app::HybridRecallPlannerInput {
            query: query.clone(),
            gate: denied,
            fts_outcome: fts_outcome.clone(),
            vector_candidates: None,
            candidate_records: vec![fts_memory.clone(), vector_memory.clone()],
        },
    );
    assert_eq!(
        denied_output.diagnostics.adapter_path.as_str(),
        "vector_degraded_to_fts"
    );
    assert_eq!(
        denied_output.results[0].record.memory_id,
        fts_memory.memory_id
    );

    let allowed = zen_agent_app::HybridRecallGateDecision {
        allowed: true,
        adapter_path_when_degraded: None,
        degraded_reason: None,
        evidence_ref: Some("memory-quality:default:epoch".to_owned()),
        readiness_state: "candidate_ready".to_owned(),
        policy_state: "enabled".to_owned(),
        privacy_state: "allowed".to_owned(),
        index_state: "available".to_owned(),
    };
    let combined = zen_agent_app::plan_hybrid_memory_recall_for_test(
        zen_agent_app::HybridRecallPlannerInput {
            query,
            gate: allowed,
            fts_outcome,
            vector_candidates: Some(Ok(vec![MemoryVectorCandidate {
                memory_id: vector_memory.memory_id.clone(),
                score: 950,
                index_revision: 1,
                source_digest: Some(zen_agent_domain::memory_vector_source_digest(
                    &vector_memory,
                )),
            }])),
            candidate_records: vec![fts_memory, vector_memory.clone()],
        },
    );
    assert_eq!(
        combined.diagnostics.adapter_path.as_str(),
        "hybrid_vector_fts"
    );
    assert_eq!(
        combined.results[0].record.memory_id,
        vector_memory.memory_id
    );
    let breakdown = combined.results[0]
        .score_breakdown
        .as_ref()
        .expect("breakdown");
    assert_eq!(breakdown.vector_score_component, Some(950));
    assert!(breakdown.normalized_score_component.is_some());
    assert!(combined.results.len() <= 4);
    assert_eq!(combined.diagnostics.zero_match_bucket, None);
    Ok(())
}

#[tokio::test]
async fn importance_review_diagnostics_expose_counts_without_raw_content() -> Result<()> {
    let policy = MemoryDepositionPolicy {
        enabled: true,
        ..MemoryDepositionPolicy::default()
    };
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_memory_deposition_policy(policy)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    let proposed = service
        .memory()
        .remember_workspace_memory(
            started.workspace_id.clone(),
            "importance proposed".to_owned(),
            "raw-importance-secret proposed".to_owned(),
        )
        .await?;
    service
        .memory()
        .propose_memory_importance_for_test(
            started.workspace_id.clone(),
            proposed.memory_id,
            MemoryImportanceTag::Medium,
            MemoryImportanceSignal::RepeatedToolFailure,
        )
        .await?;

    let committed = service
        .memory()
        .remember_workspace_memory(
            started.workspace_id.clone(),
            "importance committed".to_owned(),
            "raw-importance-secret committed".to_owned(),
        )
        .await?;
    service
        .memory()
        .propose_memory_importance_for_test(
            started.workspace_id.clone(),
            committed.memory_id.clone(),
            MemoryImportanceTag::Low,
            MemoryImportanceSignal::StableWorkspaceDecision,
        )
        .await?;
    service
        .memory()
        .commit_memory_importance_for_test(
            started.workspace_id.clone(),
            committed.memory_id,
            "operator accepted".to_owned(),
        )
        .await?;

    let rejected = service
        .memory()
        .remember_workspace_memory(
            started.workspace_id.clone(),
            "importance rejected".to_owned(),
            "raw-importance-secret rejected".to_owned(),
        )
        .await?;
    service
        .memory()
        .propose_memory_importance_for_test(
            started.workspace_id.clone(),
            rejected.memory_id.clone(),
            MemoryImportanceTag::High,
            MemoryImportanceSignal::ExplicitUserEdict,
        )
        .await?;
    service
        .memory()
        .reject_memory_importance_for_test(
            started.workspace_id.clone(),
            rejected.memory_id,
            "operator rejected".to_owned(),
        )
        .await?;

    let diagnostics = service
        .session()
        .inspect_session(started.session_id, 0, 100)
        .await?;
    let deposition = diagnostics
        .memory_deposition
        .as_ref()
        .expect("memory deposition diagnostics");

    assert_eq!(deposition.importance_proposed_count, 1);
    assert_eq!(deposition.importance_committed_count, 1);
    assert_eq!(deposition.importance_rejected_count, 1);
    assert_eq!(deposition.latest_importance_tag.as_deref(), Some("high"));
    assert_eq!(
        deposition.latest_importance_review_state.as_deref(),
        Some("rejected")
    );
    assert_eq!(
        deposition.latest_importance_source.as_deref(),
        Some("heuristic_extract")
    );

    let rendered = format!("{diagnostics:?}");
    assert!(!rendered.contains("raw-importance-secret"));
    Ok(())
}

#[test]
fn llm_compaction_readiness_reports_disabled_ready_capability_missing_and_fallback_only() {
    let disabled = zen_agent_app::build_llm_compaction_readiness_check_for_test(
        zen_agent_app::LlmCompactionReadinessInput {
            policy_enabled: false,
            configured_mode: "deterministic".to_owned(),
            provider_capable: true,
            breaker_state: "operator_disabled".to_owned(),
            breaker_reason: Some("operator_disabled".to_owned()),
            consecutive_failures: 0,
            latest_attempt_state: None,
            latest_fallback_reason: None,
            deterministic_fallback_available: true,
        },
    );
    assert_eq!(disabled.check_id, "prompt.llm_compaction");
    assert_eq!(disabled.state, "ready");
    assert_eq!(disabled.reason_code, "readiness.llm_compaction.disabled");

    let ready = zen_agent_app::build_llm_compaction_readiness_check_for_test(
        zen_agent_app::LlmCompactionReadinessInput {
            policy_enabled: true,
            configured_mode: "llm_assisted".to_owned(),
            provider_capable: true,
            breaker_state: "closed".to_owned(),
            breaker_reason: None,
            consecutive_failures: 0,
            latest_attempt_state: Some("succeeded".to_owned()),
            latest_fallback_reason: None,
            deterministic_fallback_available: true,
        },
    );
    assert_eq!(ready.state, "ready");
    assert_eq!(ready.reason_code, "readiness.llm_compaction.ready");

    let capability_missing = zen_agent_app::build_llm_compaction_readiness_check_for_test(
        zen_agent_app::LlmCompactionReadinessInput {
            provider_capable: false,
            ..zen_agent_app::LlmCompactionReadinessInput {
                policy_enabled: true,
                configured_mode: "llm_assisted".to_owned(),
                provider_capable: true,
                breaker_state: "closed".to_owned(),
                breaker_reason: None,
                consecutive_failures: 0,
                latest_attempt_state: None,
                latest_fallback_reason: None,
                deterministic_fallback_available: true,
            }
        },
    );
    assert_eq!(capability_missing.state, "warning");
    assert_eq!(
        capability_missing.reason_code,
        "readiness.llm_compaction.provider_capability_missing"
    );

    let fallback_only = zen_agent_app::build_llm_compaction_readiness_check_for_test(
        zen_agent_app::LlmCompactionReadinessInput {
            policy_enabled: true,
            configured_mode: "llm_assisted".to_owned(),
            provider_capable: true,
            breaker_state: "open".to_owned(),
            breaker_reason: Some("provider_timeout".to_owned()),
            consecutive_failures: 3,
            latest_attempt_state: Some("fell_back".to_owned()),
            latest_fallback_reason: Some("provider_timeout".to_owned()),
            deterministic_fallback_available: true,
        },
    );
    assert_eq!(fallback_only.state, "warning");
    assert_eq!(
        fallback_only.reason_code,
        "readiness.llm_compaction.fallback_only"
    );
    assert!(fallback_only
        .evidence_json
        .contains("\"side_effects\":\"none\""));
    assert!(!fallback_only
        .evidence_json
        .contains("raw provider response"));
}

#[tokio::test]
async fn readiness_reports_side_effect_free_memory_deposition_disabled() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;

    let readiness = service
        .get_readiness(zen_agent_app::ReadinessRequest::default())
        .await?;
    let check = readiness
        .checks
        .iter()
        .find(|check| check.check_id == "memory.deposition")
        .expect("memory deposition readiness check");

    assert_eq!(check.state, "ready");
    assert_eq!(check.reason_code, "readiness.memory_deposition.disabled");
    assert!(check.evidence_json.contains("\"side_effects\":\"none\""));
    assert!(check.evidence_json.contains("\"policy_enabled\":false"));
    Ok(())
}

#[tokio::test]
async fn readiness_reports_deterministic_archivist_policy_when_enabled() -> Result<()> {
    let policy = MemoryDepositionPolicy {
        enabled: true,
        archivist_mode: MemoryArchivistMode::Deterministic,
        archivist_trigger: MemoryArchivistTrigger::ExplicitOnly,
        ..MemoryDepositionPolicy::default()
    };
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_memory_deposition_policy(policy)
        .build_memory_aware()
        .await?;

    let readiness = service.get_readiness(Default::default()).await?;
    let check = readiness
        .checks
        .iter()
        .find(|check| check.check_id == "memory.deposition")
        .expect("memory deposition readiness check");
    let evidence: serde_json::Value = serde_json::from_str(&check.evidence_json)?;
    assert_eq!(check.state, "ready");
    assert_eq!(evidence["archivist_mode"], "deterministic");
    assert_eq!(evidence["archivist_trigger"], "explicit_only");
    assert_eq!(evidence["side_effects"], "none");
    Ok(())
}

#[tokio::test]
async fn managed_runtime_status_lists_node_python_without_bootstrap_side_effects() -> Result<()> {
    let resolver = ManagedRuntimeStatusResolverForTest {
        calls: Arc::new(AtomicUsize::new(0)),
    };
    let latest_bootstrap = RuntimeBootstrapEvidence {
        runtime_kind: ManagedRuntimeKind::Node,
        required_version: "22.x".to_owned(),
        resolved_version: Some("v22.11.0".to_owned()),
        state: RuntimeResolutionState::Ready,
        source: RuntimeResolutionSource::ManagedCache,
        cache_key: Some("runtime-node/windows-x64/22.x".to_owned()),
        checksum_state: Some("verified".to_owned()),
        download_source_label: Some("fixture://node/v22.11.0".to_owned()),
        path_label: Some("managed-cache".to_owned()),
        reason_code: ManagedRuntimeReasonCode::RuntimeReady,
        operator_hint: None,
        side_effects: RuntimeSideEffectMode::Download,
        source_policy_state: Some("allowed".to_owned()),
        source_policy_reason_code: Some("runtime.source_policy.allowed".to_owned()),
        source_policy_label: Some("mirror:fixture".to_owned()),
    };

    let statuses = zen_agent_app::list_managed_runtime_statuses(
        &resolver,
        zen_agent_app::ManagedRuntimeStatusInput {
            config: ManagedRuntimeConfig::default(),
            latest_bootstrap: vec![latest_bootstrap],
        },
    )
    .await?;

    assert_eq!(resolver.calls.load(Ordering::SeqCst), 2);
    assert_eq!(statuses.len(), 2);
    let node = statuses
        .iter()
        .find(|status| status.runtime_kind == "node")
        .expect("node status");
    assert_eq!(node.required_version, "22.x");
    assert_eq!(node.resolution_state, "ready");
    assert_eq!(node.resolution_source, "managed_cache");
    assert_eq!(node.reason_code, "runtime.ready");
    assert_eq!(node.side_effects, "none");
    assert_eq!(
        node.latest_bootstrap
            .as_ref()
            .expect("latest bootstrap")
            .reason_code,
        "runtime.ready"
    );
    let python = statuses
        .iter()
        .find(|status| status.runtime_kind == "python")
        .expect("python status");
    assert_eq!(python.required_version, "3.12.x");
    assert_eq!(python.resolution_state, "setup_needed");
    assert_eq!(python.reason_code, "runtime.setup_needed");
    assert_eq!(python.side_effects, "none");
    assert!(python.latest_bootstrap.is_none());
    assert!(!format!("{statuses:?}").contains("C:\\Users"));
    assert!(!format!("{statuses:?}").contains("/home/"));
    Ok(())
}

#[derive(Debug, Clone)]
struct ManagedRuntimeStatusResolverForTest {
    calls: Arc<AtomicUsize>,
}

#[async_trait]
impl RuntimeResolverPort for ManagedRuntimeStatusResolverForTest {
    async fn resolve_runtime(
        &self,
        request: RuntimeResolveRequest,
    ) -> anyhow::Result<RuntimeResolutionEvidence> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(match request.kind {
            ManagedRuntimeKind::Node => RuntimeResolutionEvidence {
                runtime_kind: ManagedRuntimeKind::Node,
                required_version: request.config.node.required_version.as_str().to_owned(),
                resolved_version: Some("v22.11.0".to_owned()),
                source: RuntimeResolutionSource::ManagedCache,
                state: RuntimeResolutionState::Ready,
                path_label: Some("managed-cache".to_owned()),
                cache_key: Some("runtime-node/windows-x64/22.x".to_owned()),
                checksum_state: Some("verified".to_owned()),
                download_source_label: Some("fixture://node/v22.11.0".to_owned()),
                reason_code: ManagedRuntimeReasonCode::RuntimeReady,
                operator_hint: None,
                side_effects: RuntimeSideEffectMode::None,
            },
            ManagedRuntimeKind::Python => RuntimeResolutionEvidence {
                runtime_kind: ManagedRuntimeKind::Python,
                required_version: request.config.python.required_version.as_str().to_owned(),
                resolved_version: None,
                source: RuntimeResolutionSource::Unresolved,
                state: RuntimeResolutionState::SetupNeeded,
                path_label: None,
                cache_key: None,
                checksum_state: Some("not_checked".to_owned()),
                download_source_label: None,
                reason_code: ManagedRuntimeReasonCode::SetupNeeded,
                operator_hint: Some("Configure a valid runtime path.".to_owned()),
                side_effects: RuntimeSideEffectMode::None,
            },
        })
    }
}

#[tokio::test]
async fn task_graph_diagnostics_explain_failure_propagation() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let required_parent_session = service.session().start_session().await?;
    let required_parent = service
        .session()
        .submit_prompt(
            required_parent_session.session_id,
            "required parent".to_owned(),
        )
        .await?;
    let required_child_session = service.session().start_session().await?;
    let required_child = service
        .session()
        .submit_prompt(
            required_child_session.session_id,
            "required failed child".to_owned(),
        )
        .await?;
    service
        .task()
        .set_task_lifecycle_for_test(required_child.task_id.clone(), TaskLifecycleState::Failed)
        .await?;
    service
        .task()
        .record_task_graph_edge_with_policy_for_test(
            required_parent.task_id.clone(),
            required_child.task_id.clone(),
            "required child failure must block parent".to_owned(),
            TaskGraphPropagationPolicy::BlockParentOnRequiredChildFailure,
        )
        .await?;

    let required_graph = service
        .task()
        .inspect_task_graph_diagnostics(required_parent.task_id)
        .await?;

    assert_eq!(required_graph.progress_state, "parent_blocked_by_child");
    assert_eq!(
        required_graph.parent_propagation_state,
        "parent_blocked_by_child"
    );
    assert_eq!(required_graph.resume_readiness, "blocked");
    assert_eq!(
        required_graph.latest_child_failure.as_deref(),
        Some(required_child.task_id.as_str())
    );

    let optional_parent_session = service.session().start_session().await?;
    let optional_parent = service
        .session()
        .submit_prompt(
            optional_parent_session.session_id,
            "optional parent".to_owned(),
        )
        .await?;
    let optional_child_session = service.session().start_session().await?;
    let optional_child = service
        .session()
        .submit_prompt(
            optional_child_session.session_id,
            "optional failed child".to_owned(),
        )
        .await?;
    service
        .task()
        .set_task_lifecycle_for_test(optional_child.task_id.clone(), TaskLifecycleState::Failed)
        .await?;
    service
        .task()
        .record_task_graph_edge_with_policy_for_test(
            optional_parent.task_id.clone(),
            optional_child.task_id.clone(),
            "optional child failure is evidence".to_owned(),
            TaskGraphPropagationPolicy::ContinueParentWithChildFailureEvidence,
        )
        .await?;

    let optional_graph = service
        .task()
        .inspect_task_graph_diagnostics(optional_parent.task_id)
        .await?;

    assert_eq!(optional_graph.progress_state, "child_failed");
    assert_eq!(optional_graph.parent_propagation_state, "parent_resumable");
    assert_eq!(optional_graph.resume_readiness, "ready");
    assert_eq!(optional_graph.redaction_marker, "names_only");
    Ok(())
}

#[test]
fn readiness_snapshot_builder_marks_missing_requested_session_blocked() -> anyhow::Result<()> {
    let snapshot = build_basic_readiness_snapshot_for_test(BasicReadinessInput {
        workspace_id: "default".to_owned(),
        session_id: Some("00000000-0000-0000-0000-000000000000".to_owned()),
        session_found: Some(false),
    })?;

    assert_eq!(snapshot.overall_state, "blocked");
    assert_eq!(snapshot.summary.blocked_count, 1);
    assert_eq!(
        snapshot.checks[0].reason_code,
        "readiness.foundation.session_not_found"
    );
    assert_eq!(
        snapshot.next_actions,
        vec!["Start a session or pass an existing session_id.".to_owned()]
    );
    Ok(())
}

#[test]
fn readiness_snapshot_builder_aggregates_warning_and_blocked_checks() -> anyhow::Result<()> {
    let snapshot =
        zen_agent_app::build_readiness_snapshot_for_test(zen_agent_app::ReadinessBuildInput {
            workspace_id: "default".to_owned(),
            session_id: Some("session-1".to_owned()),
            checks: vec![
                zen_agent_app::readiness_check_for_test(
                    "provider.capabilities",
                    zen_agent_domain::ReadinessCheckCategory::Provider,
                    zen_agent_domain::ReadinessState::Warning,
                    "readiness.provider.streaming_unsupported",
                    "streaming is unsupported",
                    serde_json::json!({"streaming_state":"unsupported"}),
                    Some(
                        "Continue without streaming or choose a streaming-capable model."
                            .to_owned(),
                    ),
                ),
                zen_agent_app::readiness_check_for_test(
                    "policy.sandbox_budget",
                    zen_agent_domain::ReadinessCheckCategory::Budget,
                    zen_agent_domain::ReadinessState::Blocked,
                    "readiness.budget.exhausted",
                    "session tool budget is exhausted",
                    serde_json::json!({"consumed_tool_units":1,"max_tool_units":1}),
                    Some("Start a new session or increase the session tool budget.".to_owned()),
                ),
            ],
        })?;

    assert_eq!(snapshot.overall_state, "blocked");
    assert_eq!(snapshot.summary.ready_count, 0);
    assert_eq!(snapshot.summary.warning_count, 1);
    assert_eq!(snapshot.summary.blocked_count, 1);
    assert_eq!(
        snapshot.next_actions,
        vec![
            "Continue without streaming or choose a streaming-capable model.".to_owned(),
            "Start a new session or increase the session tool budget.".to_owned(),
        ]
    );
    Ok(())
}

#[test]
fn mcp_static_readiness_check_reports_config_counts_without_side_effects() -> anyhow::Result<()> {
    let snapshot =
        zen_agent_app::build_readiness_snapshot_for_test(zen_agent_app::ReadinessBuildInput {
            workspace_id: "default".to_owned(),
            session_id: None,
            checks: vec![zen_agent_app::build_mcp_static_readiness_check_for_test(
                zen_agent_app::McpStaticReadinessInput {
                    config_count: 2,
                    enabled_count: 1,
                    invalid_count: 1,
                    conflict_count: 0,
                    server_states: vec!["docs:ready_static".to_owned(), "bad:blocked".to_owned()],
                    next_actions: vec!["Fix invalid MCP config bad.toml.".to_owned()],
                    trust_sources: vec![],
                    servers: vec![],
                    conflict_owners: vec![],
                },
            )],
        })?;

    let mcp = snapshot
        .checks
        .iter()
        .find(|check| check.check_id == "mcp.static_config")
        .expect("mcp check");

    assert_eq!(mcp.category, "tools");
    assert_eq!(mcp.state, "blocked");
    assert_eq!(mcp.reason_code, "readiness.mcp.invalid_config");
    assert!(mcp.evidence_json.contains("\"mcp_config_count\":2"));
    assert!(mcp
        .evidence_json
        .contains("\"mcp_static_check_side_effects\":\"none\""));
    assert_eq!(snapshot.side_effects, "none");
    Ok(())
}

#[test]
fn coder_mutation_readiness_reports_m1_contract_only() -> anyhow::Result<()> {
    let check = zen_agent_app::build_coder_mutation_tools_readiness_check_for_test(
        zen_agent_app::CoderToolReadinessInput {
            contract_ready: true,
            registered_placeholder_count: 6,
            edit_available: false,
            patch_available: false,
            git_readonly_available: false,
            reason_codes: vec![
                "coder.fs.preview.required".to_owned(),
                "coder.git.readonly".to_owned(),
            ],
            tools: vec![
                zen_agent_app::CoderToolPlaceholderReadinessInput {
                    tool_name: "native.fs.edit".to_owned(),
                    permission_level: "write".to_owned(),
                    toolset: "filesystem".to_owned(),
                    requires_approval: true,
                    availability: "setup_needed".to_owned(),
                    side_effects: "none".to_owned(),
                },
                zen_agent_app::CoderToolPlaceholderReadinessInput {
                    tool_name: "native.fs.patch".to_owned(),
                    permission_level: "write".to_owned(),
                    toolset: "filesystem".to_owned(),
                    requires_approval: true,
                    availability: "setup_needed".to_owned(),
                    side_effects: "none".to_owned(),
                },
                zen_agent_app::CoderToolPlaceholderReadinessInput {
                    tool_name: "native.git.status".to_owned(),
                    permission_level: "read".to_owned(),
                    toolset: "git".to_owned(),
                    requires_approval: false,
                    availability: "setup_needed".to_owned(),
                    side_effects: "none".to_owned(),
                },
                zen_agent_app::CoderToolPlaceholderReadinessInput {
                    tool_name: "native.git.log".to_owned(),
                    permission_level: "read".to_owned(),
                    toolset: "git".to_owned(),
                    requires_approval: false,
                    availability: "setup_needed".to_owned(),
                    side_effects: "none".to_owned(),
                },
                zen_agent_app::CoderToolPlaceholderReadinessInput {
                    tool_name: "native.git.diff".to_owned(),
                    permission_level: "read".to_owned(),
                    toolset: "git".to_owned(),
                    requires_approval: false,
                    availability: "setup_needed".to_owned(),
                    side_effects: "none".to_owned(),
                },
                zen_agent_app::CoderToolPlaceholderReadinessInput {
                    tool_name: "native.git.show".to_owned(),
                    permission_level: "read".to_owned(),
                    toolset: "git".to_owned(),
                    requires_approval: false,
                    availability: "setup_needed".to_owned(),
                    side_effects: "none".to_owned(),
                },
            ],
        },
    );

    assert_eq!(check.check_id, "coder.mutation_tools");
    assert_eq!(check.category, "tools");
    assert_eq!(check.state, "warning");
    assert_eq!(check.reason_code, "coder.fs.preview.required");
    assert!(check
        .evidence_json
        .contains("\"registered_placeholder_count\":6"));
    assert!(check
        .evidence_json
        .contains("\"tool_name\":\"native.fs.edit\""));
    assert!(check
        .evidence_json
        .contains("\"tool_name\":\"native.fs.patch\""));
    assert!(check
        .evidence_json
        .contains("\"tool_name\":\"native.git.status\""));
    assert!(check
        .evidence_json
        .contains("\"tool_name\":\"native.git.log\""));
    assert!(check
        .evidence_json
        .contains("\"tool_name\":\"native.git.diff\""));
    assert!(check
        .evidence_json
        .contains("\"tool_name\":\"native.git.show\""));
    assert!(check
        .evidence_json
        .contains("\"coder_mutation_check_side_effects\":\"none\""));
    assert_eq!(
        check.next_action.as_deref(),
        Some("Implement v0.6.7 M2 edit execution and M3 patch/git readonly adapters.")
    );
    Ok(())
}

#[test]
fn coder_mutation_readiness_reports_m2_edit_available_with_patch_git_deferred() -> anyhow::Result<()>
{
    let check = zen_agent_app::build_coder_mutation_tools_readiness_check_for_test(
        zen_agent_app::CoderToolReadinessInput {
            contract_ready: true,
            registered_placeholder_count: 6,
            edit_available: true,
            patch_available: false,
            git_readonly_available: false,
            reason_codes: vec![
                "coder.fs.edit.ready".to_owned(),
                "coder.git.readonly".to_owned(),
            ],
            tools: vec![zen_agent_app::CoderToolPlaceholderReadinessInput {
                tool_name: "native.fs.edit".to_owned(),
                permission_level: "write".to_owned(),
                toolset: "filesystem".to_owned(),
                requires_approval: true,
                availability: "available".to_owned(),
                side_effects: "workspace_write_after_approval".to_owned(),
            }],
        },
    );

    assert_eq!(check.check_id, "coder.mutation_tools");
    assert_eq!(check.state, "warning");
    assert_eq!(check.reason_code, "coder.fs.preview.required");
    assert!(check.evidence_json.contains("\"edit_available\":true"));
    assert!(check.evidence_json.contains("\"patch_available\":false"));
    assert!(check
        .evidence_json
        .contains("\"availability\":\"available\""));
    assert_eq!(
        check.next_action.as_deref(),
        Some("Implement v0.6.7 M3 patch/git readonly adapters.")
    );
    Ok(())
}

#[test]
fn coder_mutation_readiness_reports_m3_patch_and_readonly_git_available() -> anyhow::Result<()> {
    let check = zen_agent_app::build_coder_mutation_tools_readiness_check_for_test(
        zen_agent_app::CoderToolReadinessInput {
            contract_ready: true,
            registered_placeholder_count: 6,
            edit_available: true,
            patch_available: true,
            git_readonly_available: true,
            reason_codes: vec![
                "coder.fs.edit.ready".to_owned(),
                "coder.fs.patch.ready".to_owned(),
                "coder.git.readonly".to_owned(),
            ],
            tools: vec![
                zen_agent_app::CoderToolPlaceholderReadinessInput {
                    tool_name: "native.fs.edit".to_owned(),
                    permission_level: "write".to_owned(),
                    toolset: "filesystem".to_owned(),
                    requires_approval: true,
                    availability: "available".to_owned(),
                    side_effects: "workspace_write_after_approval".to_owned(),
                },
                zen_agent_app::CoderToolPlaceholderReadinessInput {
                    tool_name: "native.fs.patch".to_owned(),
                    permission_level: "write".to_owned(),
                    toolset: "filesystem".to_owned(),
                    requires_approval: true,
                    availability: "available".to_owned(),
                    side_effects: "workspace_write_after_approval".to_owned(),
                },
                zen_agent_app::CoderToolPlaceholderReadinessInput {
                    tool_name: "native.git.status".to_owned(),
                    permission_level: "read".to_owned(),
                    toolset: "git".to_owned(),
                    requires_approval: false,
                    availability: "available".to_owned(),
                    side_effects: "none".to_owned(),
                },
            ],
        },
    );

    assert_eq!(check.check_id, "coder.mutation_tools");
    assert_eq!(check.state, "ready");
    assert_eq!(check.reason_code, "coder.git.readonly");
    assert!(check.evidence_json.contains("\"edit_available\":true"));
    assert!(check.evidence_json.contains("\"patch_available\":true"));
    assert!(check
        .evidence_json
        .contains("\"git_readonly_available\":true"));
    assert!(check
        .evidence_json
        .contains("\"tool_name\":\"native.fs.patch\""));
    assert!(check
        .evidence_json
        .contains("\"tool_name\":\"native.git.status\""));
    assert_eq!(check.next_action, None);
    Ok(())
}

#[test]
fn mcp_static_readiness_includes_per_server_state_and_trust_evidence() -> anyhow::Result<()> {
    let check = zen_agent_app::build_mcp_static_readiness_check_for_test(
        zen_agent_app::McpStaticReadinessInput {
            config_count: 1,
            enabled_count: 1,
            invalid_count: 0,
            conflict_count: 0,
            server_states: vec![],
            next_actions: vec![],
            trust_sources: vec![zen_agent_app::ExternalSourceTrustReadinessSourceInput {
                source_kind: "mcp".to_owned(),
                source_id: "mcp.docs".to_owned(),
                trust_policy_ref: Some("trust.mcp.docs".to_owned()),
                readiness_state: "trusted".to_owned(),
                allowed_credential_scopes: vec!["mcp".to_owned()],
                requested_credential_scope: Some("mcp".to_owned()),
                allowed_transports: vec!["stdio".to_owned()],
                requested_transport: Some("stdio".to_owned()),
                allow_network_egress: false,
                allow_local_process: true,
                secret_injection_mode: "env_key_reference_only".to_owned(),
                diagnostics_visibility: "redacted".to_owned(),
                approval_requirement_override: None,
                redaction_policy_ref: Some("redact.default".to_owned()),
                reason_code: None,
            }],
            servers: vec![zen_agent_app::McpServerStaticReadinessInput {
                server_id: "docs".to_owned(),
                display_name: "Docs".to_owned(),
                state: "catalog_visible".to_owned(),
                reason_code: "mcp.config.static_ready".to_owned(),
                enabled: true,
                transport: "stdio".to_owned(),
                read_only: true,
                startup_policy: "manual".to_owned(),
                credential_refs: vec!["env:DOCS_TOKEN".to_owned()],
                allowed_tool_name_prefixes: vec!["search_".to_owned()],
                allowed_resource_uri_prefixes: vec!["file:///".to_owned()],
                trust_policy_ref: Some("trust.mcp.docs".to_owned()),
                trust_state: "trusted".to_owned(),
                allow_local_process: true,
                allow_network_egress: false,
                next_action: None,
                authorization_state: None,
                authorization_reason_code: None,
                authorization_expiry: None,
                authorization_redaction_marker: None,
            }],
            conflict_owners: vec![],
        },
    );

    assert_eq!(check.check_id, "mcp.static_config");
    assert_eq!(check.reason_code, "readiness.mcp.static_ready");
    assert!(check.evidence_json.contains("\"mcp_servers\""));
    assert!(check.evidence_json.contains("\"server_id\":\"docs\""));
    assert!(check
        .evidence_json
        .contains("\"state\":\"catalog_visible\""));
    assert!(check.evidence_json.contains("\"trust_state\":\"trusted\""));
    assert!(check.evidence_json.contains("\"read_only\":true"));
    assert!(check
        .evidence_json
        .contains("\"mcp_static_check_side_effects\":\"none\""));
    assert!(!check.evidence_json.contains("DOCS_TOKEN_VALUE"));
    Ok(())
}

#[test]
fn remote_registry_static_readiness_reports_trust_and_credential_posture() {
    use zen_agent_app::{
        build_registry_static_readiness_check, RegistryStaticReadinessInput,
        RegistryStaticReadinessSourceInput,
    };

    let check = build_registry_static_readiness_check(RegistryStaticReadinessInput {
        source_count: 1,
        invalid_count: 0,
        trust_blocked_count: 0,
        credential_missing_count: 0,
        sources: vec![RegistryStaticReadinessSourceInput {
            registry_id: "registry.docs".to_owned(),
            display_name: "Docs Registry".to_owned(),
            transport: "http".to_owned(),
            enabled: true,
            state: "configured".to_owned(),
            reason_code: "remote_registry.entry.review_required".to_owned(),
            trust_policy_ref: Some("trust.registry.docs".to_owned()),
            trust_state: "needs_review".to_owned(),
            credential_refs: vec!["credential.registry.docs".to_owned()],
            index_url_summary: "https://registry.example.test".to_owned(),
            network_egress_allowed: true,
            latest_refresh_reason_code: None,
            latest_refresh_entry_count: None,
            latest_refresh_blocked_entry_count: None,
            latest_refresh_degraded_entry_count: None,
            next_action: Some("Review registry policy before refresh.".to_owned()),
        }],
    });

    assert_eq!(check.check_id, "registry.static_config");
    assert_eq!(check.reason_code, "readiness.registry.review_needed");
    assert!(check.evidence_json.contains("registry.docs"));
    assert!(check.evidence_json.contains("\"side_effects\":\"none\""));
}

#[tokio::test]
async fn remote_registry_refresh_records_evidence_without_import_or_visible_tools() -> Result<()> {
    let db_url = temp_db_url("remote-registry-refresh");
    let registry_index = write_remote_registry_fixture_index()?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(db_url.clone())
        .build_remote_registry(registry_index.to_string_lossy().to_string())
        .await?;

    let before = service.diagnostics().inspect_tool_diagnostics().await?;
    let outcome = service
        .extensions()
        .refresh_remote_registry("registry.docs".to_owned())
        .await?;
    let after = service.diagnostics().inspect_tool_diagnostics().await?;

    assert_eq!(outcome.registry_id, "registry.docs");
    assert!(matches!(
        outcome.reason_code.as_str(),
        "remote_registry.refresh.succeeded"
            | "remote_registry.fetch.failed"
            | "remote_registry.fetch.timeout"
    ));
    assert_eq!(after.visible_tool_count, before.visible_tool_count);
    assert!(!after
        .tools
        .iter()
        .any(|tool| tool.name.contains("docs-search")));
    assert!(!serde_json::to_string(&outcome)?.contains("sk-live-secret"));
    Ok(())
}

#[tokio::test]
async fn remote_registry_readiness_projects_cached_refresh_evidence_without_fetching() -> Result<()>
{
    let db_url = temp_db_url("remote-registry-readiness-cache");
    let registry_index = write_remote_registry_fixture_index()?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(db_url.clone())
        .build_remote_registry(registry_index.to_string_lossy().to_string())
        .await?;

    service
        .extensions()
        .refresh_remote_registry("registry.docs".to_owned())
        .await?;
    let readiness = service
        .get_readiness(zen_agent_app::ReadinessRequest::default())
        .await?;

    let registry = readiness
        .checks
        .iter()
        .find(|check| check.check_id == "registry.static_config")
        .expect("registry readiness");
    assert!(registry.evidence_json.contains("latest_refresh"));
    assert!(registry.evidence_json.contains("\"side_effects\":\"none\""));
    assert!(!registry.evidence_json.contains("catalog_entries"));
    Ok(())
}

#[test]
fn mcp_static_readiness_blocks_trust_blocked_servers() {
    let check = zen_agent_app::build_mcp_static_readiness_check_for_test(
        zen_agent_app::McpStaticReadinessInput {
            config_count: 1,
            enabled_count: 1,
            invalid_count: 0,
            conflict_count: 0,
            server_states: vec![],
            next_actions: vec!["Review MCP trust policy for docs.".to_owned()],
            trust_sources: vec![],
            servers: vec![zen_agent_app::McpServerStaticReadinessInput {
                server_id: "docs".to_owned(),
                display_name: "Docs".to_owned(),
                state: "trust_blocked".to_owned(),
                reason_code: "mcp.trust.blocked".to_owned(),
                enabled: true,
                transport: "stdio".to_owned(),
                read_only: true,
                startup_policy: "manual".to_owned(),
                credential_refs: vec![],
                allowed_tool_name_prefixes: vec![],
                allowed_resource_uri_prefixes: vec![],
                trust_policy_ref: Some("trust.mcp.docs".to_owned()),
                trust_state: "blocked".to_owned(),
                allow_local_process: false,
                allow_network_egress: false,
                next_action: Some("Review MCP trust policy for docs.".to_owned()),
                authorization_state: None,
                authorization_reason_code: None,
                authorization_expiry: None,
                authorization_redaction_marker: None,
            }],
            conflict_owners: vec![],
        },
    );

    assert_eq!(check.state, "blocked");
    assert_eq!(check.reason_code, "readiness.mcp.trust_blocked");
    assert!(check.evidence_json.contains("mcp.trust.blocked"));
}

#[test]
fn executable_source_readiness_reports_plugin_and_skill_state_without_side_effects() {
    let check = zen_agent_app::build_local_executable_sources_readiness_check_for_test(
        zen_agent_app::LocalExecutableSourcesReadinessInput {
            source_count: 2,
            plugin_source_count: 1,
            skill_package_source_count: 1,
            tool_count: 1,
            enabled_count: 1,
            disabled_count: 1,
            invalid_manifest_count: 0,
            trust_blocked_count: 0,
            sandbox_blocked_count: 0,
            setup_needed_count: 0,
            conflicted_count: 0,
            approval_required_count: 1,
            reason_codes: vec![
                "executable_source.catalog.visible".to_owned(),
                "executable_source.config.disabled".to_owned(),
            ],
            sources: vec![zen_agent_app::LocalExecutableSourceReadinessInput {
                source_kind: "plugin.local".to_owned(),
                source_id: "plugin.local.echo".to_owned(),
                source_version: "0.1.0".to_owned(),
                display_name: "Echo Plugin".to_owned(),
                enabled: true,
                state: "catalog_visible".to_owned(),
                reason_code: "executable_source.catalog.visible".to_owned(),
                trust_policy_ref: Some("trust.plugin.local.echo".to_owned()),
                required_sandbox_capabilities: vec!["local_process".to_owned()],
                requires_approval_count: 1,
                tool_count: 1,
                normalized_tool_names: vec!["plugin_echo_run".to_owned()],
                required_env_names: vec!["ECHO_TOKEN".to_owned()],
                required_config_keys: vec!["echo.endpoint".to_owned()],
                next_action: None,
            }],
        },
    );

    assert_eq!(check.check_id, "executable_sources.local");
    assert_eq!(check.state, "warning");
    assert_eq!(
        check.reason_code,
        "readiness.executable_sources.approval_required"
    );
    assert!(check.evidence_json.contains("\"side_effects\":\"none\""));
    assert!(check.evidence_json.contains("\"plugin.local\""));
    assert!(check
        .evidence_json
        .contains("\"skill_package_source_count\":1"));
    assert!(check.evidence_json.contains("\"ECHO_TOKEN\""));
    assert!(!check.evidence_json.contains("SECRET_VALUE"));
}

#[test]
fn executable_source_readiness_blocks_invalid_or_trust_blocked_sources() {
    let check = zen_agent_app::build_local_executable_sources_readiness_check_for_test(
        zen_agent_app::LocalExecutableSourcesReadinessInput {
            source_count: 1,
            plugin_source_count: 1,
            skill_package_source_count: 0,
            tool_count: 0,
            enabled_count: 1,
            disabled_count: 0,
            invalid_manifest_count: 1,
            trust_blocked_count: 0,
            sandbox_blocked_count: 0,
            setup_needed_count: 0,
            conflicted_count: 0,
            approval_required_count: 0,
            reason_codes: vec!["executable_source.manifest.invalid_shape".to_owned()],
            sources: vec![],
        },
    );

    assert_eq!(check.state, "blocked");
    assert_eq!(
        check.reason_code,
        "readiness.executable_sources.invalid_manifest"
    );
}

#[test]
fn plugin_and_skill_executable_readiness_checks_have_stable_ids() {
    let plugin = zen_agent_app::build_local_plugin_executable_readiness_check_for_test(
        zen_agent_app::LocalExecutableSourcesReadinessInput::default(),
    );
    let skill = zen_agent_app::build_skill_executable_readiness_check_for_test(
        zen_agent_app::LocalExecutableSourcesReadinessInput::default(),
    );

    assert_eq!(plugin.check_id, "plugins.local");
    assert_eq!(
        plugin.reason_code,
        "readiness.plugins.local_none_configured"
    );
    assert_eq!(skill.check_id, "skills.executable");
    assert_eq!(
        skill.reason_code,
        "readiness.skills.executable_none_configured"
    );
    assert!(plugin.evidence_json.contains("\"side_effects\":\"none\""));
    assert!(skill.evidence_json.contains("\"side_effects\":\"none\""));
}

#[test]
fn credential_readiness_reports_missing_env_key_without_secret_value() {
    let check = zen_agent_app::build_credential_readiness_check_for_test(
        zen_agent_app::CredentialReadinessInput {
            total_count: 1,
            configured_count: 0,
            missing_count: 1,
            invalid_count: 0,
            disabled_count: 0,
            setup_needed_count: 0,
            missing_env_keys: vec!["OPENAI_API_KEY".to_owned()],
            redaction_markers: vec!["redacted".to_owned()],
            reason_codes: vec!["credential.missing_env_key".to_owned()],
            references: vec![],
        },
    );

    assert_eq!(check.category, "credential");
    assert_eq!(check.state, "blocked");
    assert_eq!(check.reason_code, "readiness.credential.missing");
    assert!(check.evidence_json.contains("OPENAI_API_KEY"));
    assert!(check.evidence_json.contains("redacted"));
    assert!(!check.evidence_json.contains("sk-live-secret"));
}

#[test]
fn credential_readiness_is_ready_when_no_references_are_configured() {
    let check = zen_agent_app::build_credential_readiness_check_for_test(
        zen_agent_app::CredentialReadinessInput::default(),
    );

    assert_eq!(check.category, "credential");
    assert_eq!(check.state, "ready");
    assert_eq!(check.reason_code, "readiness.credential.none_configured");
}

#[test]
fn hook_lifecycle_readiness_reports_empty_baseline_without_execution() {
    let check = zen_agent_app::build_hook_lifecycle_readiness_check_for_test(
        zen_agent_app::HookReadinessInput::default(),
    );

    assert_eq!(check.check_id, "hook.lifecycle");
    assert_eq!(check.category, "hook");
    assert_eq!(check.state, "ready");
    assert_eq!(check.reason_code, "readiness.hook.none_configured");
    assert!(check.evidence_json.contains("\"side_effects\":\"none\""));
    assert!(check.evidence_json.contains("user_prompt_submitted"));
    assert!(!check.evidence_json.contains("sk-live-secret"));
}

#[test]
fn hook_lifecycle_readiness_blocks_external_execution_kinds() {
    let check = zen_agent_app::build_hook_lifecycle_readiness_check_for_test(
        zen_agent_app::HookReadinessInput {
            total_count: 1,
            enabled_count: 1,
            disabled_count: 0,
            blocked_count: 0,
            setup_needed_count: 0,
            audit_only_count: 0,
            external_execution_blocked_count: 1,
            trusted_count: 0,
            needs_review_count: 1,
            trust_blocked_count: 0,
            unknown_trust_count: 0,
            supported_lifecycle_events: vec!["pre_tool_use".to_owned()],
            blocked_reasons: vec!["hook.action.execution_deferred".to_owned()],
            reason_codes: vec!["hook.action.execution_deferred".to_owned()],
        },
    );

    assert_eq!(check.category, "hook");
    assert_eq!(check.state, "blocked");
    assert_eq!(
        check.reason_code,
        "readiness.hook.external_execution_deferred"
    );
    assert!(check
        .evidence_json
        .contains("hook.action.execution_deferred"));
    assert!(check.evidence_json.contains("\"side_effects\":\"none\""));
}

#[test]
fn hook_diagnostics_redacts_credential_references() -> Result<()> {
    let definition = hook_definition_for_diagnostics(
        "00000000-0000-0000-0000-000000000651",
        "audit-user-prompt",
        HookLifecycleEvent::UserPromptSubmitted,
        HookActionKind::AuditOnly,
        vec![CredentialReference::new("workspace.hook.default")?],
    )?;

    let diagnostics = zen_agent_app::build_hook_diagnostics_snapshot(vec![definition], None);
    let serialized = serde_json::to_string(&diagnostics)?;

    assert_eq!(diagnostics.total_count, 1);
    assert_eq!(diagnostics.side_effects, "none");
    assert_eq!(diagnostics.redaction_marker, "credential_refs_redacted");
    assert!(serialized.contains("credential_refs_redacted"));
    assert!(serialized.contains("credential:workspace.hook.default"));
    assert!(!serialized.contains("sk-live-secret"));
    Ok(())
}

#[tokio::test]
async fn hook_diagnostics_app_service_can_disable_enable_and_dry_run() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect(&temp_db_url("hook-diagnostics-service")).await?;
    store
        .upsert_hook_definition(hook_definition_for_diagnostics(
            "00000000-0000-0000-0000-000000000652",
            "audit-pre-tool",
            HookLifecycleEvent::PreToolUse,
            HookActionKind::AuditOnly,
            vec![],
        )?)
        .await?;
    store
        .upsert_hook_definition(hook_definition_for_diagnostics(
            "00000000-0000-0000-0000-000000000653",
            "external-pre-tool",
            HookLifecycleEvent::PreToolUse,
            HookActionKind::ExternalCommand,
            vec![],
        )?)
        .await?;
    store
        .upsert_hook_definition(hook_definition_for_diagnostics(
            "00000000-0000-0000-0000-000000000654",
            "audit-post-tool",
            HookLifecycleEvent::PostToolUse,
            HookActionKind::AuditOnly,
            vec![],
        )?)
        .await?;
    let service = zen_agent_app::HookAppService::new(Arc::new(store.clone()));

    let disabled = service
        .set_hook_enabled(HookName::new("audit-pre-tool")?, false)
        .await?
        .expect("disabled hook");
    assert_eq!(disabled.state, HookState::Disabled);
    assert_eq!(
        disabled.blocked_reason.as_deref(),
        Some("hook.disabled_by_operator")
    );

    let enabled = service
        .set_hook_enabled(HookName::new("audit-pre-tool")?, true)
        .await?
        .expect("enabled hook");
    assert_eq!(enabled.state, HookState::Enabled);
    assert_eq!(enabled.blocked_reason, None);

    let diagnostics = service
        .dry_run_lifecycle(HookLifecycleEvent::PreToolUse)
        .await?;
    let projection = diagnostics
        .latest_dry_run_projection
        .as_ref()
        .expect("dry-run projection");
    assert_eq!(diagnostics.side_effects, "none");
    assert_eq!(projection.matched_count, 2);
    assert_eq!(projection.eligible_count, 1);
    assert_eq!(projection.blocked_count, 1);
    assert_eq!(projection.skipped_count, 1);
    assert_eq!(projection.side_effects, "none");

    let eligibility = store
        .evaluate_eligibility(HookEligibilityRequest {
            lifecycle_event: HookLifecycleEvent::PreToolUse,
            dry_run_mode: HookDryRunMode::InspectOnly,
        })
        .await?;
    assert_eq!(eligibility.len(), 2);
    assert!(eligibility.iter().any(|item| item.matched));
    assert!(serde_json::to_string(&diagnostics)?.contains("credential_refs_redacted"));
    Ok(())
}

#[tokio::test]
async fn hook_audit_app_service_observes_trust_and_deferred_actions() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect(&temp_db_url("hook-audit-app-service")).await?;
    store
        .upsert_hook_definition(hook_definition_for_diagnostics(
            "00000000-0000-0000-0000-000000000661",
            "audit-user-prompt",
            HookLifecycleEvent::UserPromptSubmitted,
            HookActionKind::AuditOnly,
            vec![CredentialReference::new("workspace.hook.default")?],
        )?)
        .await?;
    store
        .upsert_hook_definition(external_hook_definition_for_diagnostics(
            "00000000-0000-0000-0000-000000000662",
            "missing-policy-hook",
            HookLifecycleEvent::UserPromptSubmitted,
            HookActionKind::AuditOnly,
            vec![],
        )?)
        .await?;
    store
        .upsert_hook_definition(hook_definition_for_diagnostics(
            "00000000-0000-0000-0000-000000000663",
            "trusted-deferred-hook",
            HookLifecycleEvent::UserPromptSubmitted,
            HookActionKind::ExternalCommand,
            vec![CredentialReference::new("plugin.hook.default")?],
        )?)
        .await?;
    store
        .upsert_trust_policy(hook_trust_policy(
            "00000000-0000-0000-0000-000000000664",
            "plugin.external",
            ExternalSourceTrustReadinessState::Trusted,
            vec![CredentialScope::Plugin],
        )?)
        .await?;

    let service = zen_agent_app::HookAppService::new_with_audit_and_trust(
        Arc::new(store.clone()),
        Arc::new(store.clone()),
        Arc::new(store.clone()),
    );
    let observation = service
        .observe_lifecycle_event(HookLifecycleObservationRequest {
            lifecycle_event: HookLifecycleEvent::UserPromptSubmitted,
            dry_run_mode: HookDryRunMode::InspectOnly,
        })
        .await?;

    assert_eq!(observation.observed_count, 3);
    assert_eq!(observation.matched_count, 3);
    assert_eq!(observation.blocked_count, 2);
    assert!(observation
        .side_effects
        .contains(&"hook.action.execution_deferred".to_owned()));
    assert!(observation.audit_events.iter().any(|event| {
        event.hook_name == "missing-policy-hook"
            && event.trust_state == "blocked"
            && event.blocked_reason.as_deref() == Some("hook.trust_policy.missing")
    }));
    assert!(observation.audit_events.iter().any(|event| {
        event.hook_name == "trusted-deferred-hook"
            && event.trust_state == "trusted"
            && event
                .blocked_reason
                .as_deref()
                .is_some_and(|reason| reason == "hook.action.execution_deferred")
    }));

    let audit_events = service
        .list_hook_audit_events(HookAuditEventQuery::new(
            Some(HookName::new("audit-user-prompt")?),
            Some(HookLifecycleEvent::UserPromptSubmitted),
            10,
        )?)
        .await?;
    assert_eq!(audit_events.len(), 1);
    let serialized = serde_json::to_string(&observation)?;
    assert!(serialized.contains("credential:workspace.hook.default"));
    assert!(!serialized.contains("sk-live-secret"));
    Ok(())
}

#[tokio::test]
async fn hook_lifecycle_readiness_uses_registry_without_side_effects() -> Result<()> {
    let db_url = temp_db_url("hook-readiness-registry-ready");
    let store = hook_fixture_store(&db_url).await?;
    store
        .upsert_hook_definition(hook_definition_for_diagnostics(
            "00000000-0000-0000-0000-000000000655",
            "audit-ready-hook",
            HookLifecycleEvent::UserPromptSubmitted,
            HookActionKind::AuditOnly,
            vec![CredentialReference::new("workspace.hook.ready")?],
        )?)
        .await?;
    let service = zen_agent_app::RuntimeBuilder::sqlite_defaults()
        .with_database_url(db_url.clone())
        .with_workspace_root(unique_workspace("hook-readiness")?)
        .with_sqlite_runtime_state_store(store.clone())
        .with_hook_registry(Arc::new(store))
        .build()
        .await?;

    let readiness = service
        .get_readiness(zen_agent_app::ReadinessRequest::default())
        .await?;
    let hook = readiness
        .checks
        .iter()
        .find(|check| check.check_id == "hook.lifecycle")
        .expect("hook readiness check");

    assert_eq!(hook.category, "hook");
    assert_eq!(hook.state, "ready");
    assert_eq!(hook.reason_code, "readiness.hook.ready");
    assert!(hook.evidence_json.contains("\"total_count\":1"));
    assert!(hook.evidence_json.contains("\"side_effects\":\"none\""));
    assert!(!hook.evidence_json.contains("sk-live-secret"));
    assert_eq!(readiness.side_effects, "none");
    Ok(())
}

#[tokio::test]
async fn session_diagnostics_include_local_ecosystem_summary() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let diagnostics = service
        .session()
        .inspect_session(started.session_id, 0, 32)
        .await
        .expect("diagnostics");

    let ecosystem = diagnostics
        .local_ecosystem
        .expect("local ecosystem diagnostics");

    assert_eq!(ecosystem.side_effects, "none");
    assert_eq!(
        ecosystem.visible_tool_count + ecosystem.hidden_tool_count,
        ecosystem.tools.len() as u32
    );
    Ok(())
}

#[tokio::test]
async fn hook_lifecycle_readiness_blocks_external_hook_actions_from_registry() -> Result<()> {
    let db_url = temp_db_url("hook-readiness-registry-blocked");
    let store = hook_fixture_store(&db_url).await?;
    store
        .upsert_hook_definition(hook_definition_for_diagnostics(
            "00000000-0000-0000-0000-000000000656",
            "external-blocked-hook",
            HookLifecycleEvent::PreToolUse,
            HookActionKind::ExternalCommand,
            vec![],
        )?)
        .await?;
    let service = zen_agent_app::RuntimeBuilder::sqlite_defaults()
        .with_database_url(db_url.clone())
        .with_workspace_root(unique_workspace("hook-runtime")?)
        .with_sqlite_runtime_state_store(store.clone())
        .with_hook_registry(Arc::new(store))
        .build()
        .await?;

    let readiness = service
        .get_readiness(zen_agent_app::ReadinessRequest::default())
        .await?;
    let hook = readiness
        .checks
        .iter()
        .find(|check| check.check_id == "hook.lifecycle")
        .expect("hook readiness check");

    assert_eq!(hook.category, "hook");
    assert_eq!(hook.state, "blocked");
    assert_eq!(
        hook.reason_code,
        "readiness.hook.external_execution_deferred"
    );
    assert!(hook
        .evidence_json
        .contains("hook.action.execution_deferred"));
    assert!(hook.evidence_json.contains("\"side_effects\":\"none\""));
    Ok(())
}

#[tokio::test]
async fn session_runtime_forwards_hook_lifecycle_events_best_effort() -> Result<()> {
    let observer = RecordingHookLifecycleObserver::default();
    let service = zen_agent_app::RuntimeBuilder::sqlite_defaults()
        .with_database_url(temp_db_url("hook-runtime-observer"))
        .with_workspace_root(unique_workspace("hook-runtime-observer")?)
        .with_hook_lifecycle_observer(Arc::new(observer.clone()))
        .build()
        .await?;
    let started = service.session().start_session().await?;

    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.echo {\"text\":\"hook lifecycle\"}".to_owned(),
        )
        .await?;

    let events = observer.events();
    assert!(events.contains(&HookLifecycleEvent::UserPromptSubmitted));
    assert!(events.contains(&HookLifecycleEvent::PreToolUse));
    assert!(events.contains(&HookLifecycleEvent::PostToolUse));
    assert!(events.contains(&HookLifecycleEvent::AssistantTurnCompleted));
    Ok(())
}

#[tokio::test]
async fn session_runtime_ignores_hook_lifecycle_observer_errors() -> Result<()> {
    let observer = RecordingHookLifecycleObserver::failing();
    let service = zen_agent_app::RuntimeBuilder::sqlite_defaults()
        .with_database_url(temp_db_url("hook-runtime-observer-failing"))
        .with_workspace_root(unique_workspace("hook-runtime-observer-failing")?)
        .with_hook_lifecycle_observer(Arc::new(observer.clone()))
        .build()
        .await?;
    let started = service.session().start_session().await?;

    let reply = service
        .session()
        .submit_prompt(started.session_id, "hello despite hook failure".to_owned())
        .await?;

    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert!(observer
        .events()
        .contains(&HookLifecycleEvent::UserPromptSubmitted));
    Ok(())
}

#[test]
fn external_source_trust_readiness_blocks_missing_policy_for_credential_scope() {
    let check = zen_agent_app::build_external_source_trust_readiness_check_for_test(
        zen_agent_app::ExternalSourceTrustReadinessInput {
            source_count: 1,
            trusted_count: 0,
            needs_review_count: 0,
            blocked_count: 1,
            missing_policy_count: 1,
            reason_codes: vec!["external_source_trust.missing_policy".to_owned()],
            sources: vec![zen_agent_app::ExternalSourceTrustReadinessSourceInput {
                source_kind: "provider".to_owned(),
                source_id: "provider.default".to_owned(),
                trust_policy_ref: None,
                readiness_state: "blocked".to_owned(),
                allowed_credential_scopes: vec![],
                requested_credential_scope: Some("provider".to_owned()),
                allowed_transports: vec![],
                requested_transport: Some("local".to_owned()),
                allow_network_egress: false,
                allow_local_process: false,
                secret_injection_mode: "none".to_owned(),
                diagnostics_visibility: "redacted_summary".to_owned(),
                approval_requirement_override: None,
                redaction_policy_ref: None,
                reason_code: Some("external_source_trust.missing_policy".to_owned()),
            }],
        },
    );

    assert_eq!(check.check_id, "external_source_trust.policy");
    assert_eq!(check.category, "policy");
    assert_eq!(check.state, "blocked");
    assert_eq!(check.reason_code, "readiness.external_source_trust.blocked");
    assert!(check.evidence_json.contains("\"side_effects\":\"none\""));
    assert!(check.evidence_json.contains("provider.default"));
}

#[test]
fn external_source_trust_readiness_reports_trusted_sources_without_secret_values() {
    let check = zen_agent_app::build_external_source_trust_readiness_check_for_test(
        zen_agent_app::ExternalSourceTrustReadinessInput {
            source_count: 1,
            trusted_count: 1,
            needs_review_count: 0,
            blocked_count: 0,
            missing_policy_count: 0,
            reason_codes: vec![],
            sources: vec![zen_agent_app::ExternalSourceTrustReadinessSourceInput {
                source_kind: "mcp".to_owned(),
                source_id: "mcp.docs".to_owned(),
                trust_policy_ref: Some("mcp.docs".to_owned()),
                readiness_state: "trusted".to_owned(),
                allowed_credential_scopes: vec!["mcp".to_owned()],
                requested_credential_scope: Some("mcp".to_owned()),
                allowed_transports: vec!["stdio".to_owned()],
                requested_transport: Some("stdio".to_owned()),
                allow_network_egress: false,
                allow_local_process: true,
                secret_injection_mode: "env_reference_only".to_owned(),
                diagnostics_visibility: "redacted_summary".to_owned(),
                approval_requirement_override: Some("default".to_owned()),
                redaction_policy_ref: Some("default-redaction".to_owned()),
                reason_code: None,
            }],
        },
    );

    assert_eq!(check.state, "ready");
    assert_eq!(check.reason_code, "readiness.external_source_trust.ready");
    assert!(check.evidence_json.contains("mcp.docs"));
    assert!(check.evidence_json.contains("redacted_summary"));
    assert!(!check.evidence_json.contains("sk-live-secret"));
}

#[test]
fn mcp_credential_readiness_is_side_effect_free_and_redacted() {
    let check = zen_agent_app::build_mcp_credential_readiness_check_for_test(
        zen_agent_app::CredentialReadinessInput {
            total_count: 1,
            configured_count: 0,
            missing_count: 1,
            invalid_count: 0,
            disabled_count: 0,
            setup_needed_count: 0,
            missing_env_keys: vec!["ZEN_AGENT_MCP_DOCS_TOKEN".to_owned()],
            redaction_markers: vec!["redacted".to_owned()],
            reason_codes: vec!["credential.missing_env_key".to_owned()],
            references: vec![zen_agent_app::CredentialReadinessReferenceInput {
                credential_ref: "credential.mcp.docs".to_owned(),
                kind: "api_key".to_owned(),
                scope: "mcp".to_owned(),
                source: "env".to_owned(),
                state: "missing".to_owned(),
                missing_env_key: Some("ZEN_AGENT_MCP_DOCS_TOKEN".to_owned()),
                last_checked_at: None,
                rotation_hint: None,
                redaction_marker: "redacted".to_owned(),
                reason_code: Some("credential.missing_env_key".to_owned()),
            }],
        },
    );

    assert_eq!(check.check_id, "mcp.credential_refs");
    assert_eq!(check.state, "blocked");
    assert!(check.evidence_json.contains("credential.mcp.docs"));
    assert!(check.evidence_json.contains("ZEN_AGENT_MCP_DOCS_TOKEN"));
    assert!(check.evidence_json.contains("\"side_effects\":\"none\""));
    assert!(!check.evidence_json.contains("sk-live-secret"));
}

#[test]
fn credential_readiness_evidence_lists_redacted_metadata_references() {
    let check = zen_agent_app::build_credential_readiness_check_for_test(
        zen_agent_app::CredentialReadinessInput {
            total_count: 1,
            configured_count: 1,
            missing_count: 0,
            invalid_count: 0,
            disabled_count: 0,
            setup_needed_count: 0,
            missing_env_keys: vec!["ZEN_AGENT_TEST_API_KEY".to_owned()],
            redaction_markers: vec!["redacted".to_owned()],
            reason_codes: vec![],
            references: vec![zen_agent_app::CredentialReadinessReferenceInput {
                credential_ref: "provider.openai.default".to_owned(),
                kind: "api_key".to_owned(),
                scope: "provider".to_owned(),
                source: "env".to_owned(),
                state: "configured".to_owned(),
                missing_env_key: Some("ZEN_AGENT_TEST_API_KEY".to_owned()),
                last_checked_at: Some("2026-05-22T00:00:00Z".to_owned()),
                rotation_hint: Some("not_tracked".to_owned()),
                redaction_marker: "redacted".to_owned(),
                reason_code: None,
            }],
        },
    );

    assert_eq!(check.check_id, "credential.metadata");
    assert!(check.evidence_json.contains("provider.openai.default"));
    assert!(check.evidence_json.contains("ZEN_AGENT_TEST_API_KEY"));
    assert!(check.evidence_json.contains("redacted"));
    assert!(!check.evidence_json.contains("sk-m2-secret-value"));
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn readiness_uses_credential_pool_metadata_without_runtime_side_effects() -> Result<()> {
    let _guard = env_lock();
    std::env::set_var("ZEN_AGENT_TEST_M2_READY", "sk-m2-runtime-secret");
    let db_url = temp_db_url("readiness-credential-pool");
    let pool = LocalCredentialPool::new(vec![CredentialDefinition::env(
        CredentialReference::new("provider.openai.default")?,
        CredentialScope::Provider,
        CredentialKind::ApiKey,
        "ZEN_AGENT_TEST_M2_READY",
    )]);
    let service = zen_agent_app::RuntimeBuilder::sqlite_defaults()
        .with_database_url(db_url.clone())
        .with_workspace_root(unique_workspace("credential-readiness")?)
        .with_credential_pool(std::sync::Arc::new(pool))
        .build()
        .await?;
    let started = service.session().start_session().await?;
    let before_events = service
        .session()
        .list_runtime_events_after(started.session_id.clone(), 0)
        .await?;

    let readiness = service
        .get_readiness(zen_agent_app::ReadinessRequest {
            session_id: Some(started.session_id.clone()),
            ..zen_agent_app::ReadinessRequest::default()
        })
        .await?;
    let credential = readiness
        .checks
        .iter()
        .find(|check| check.check_id == "credential.metadata")
        .expect("credential readiness check");

    assert_eq!(credential.state, "ready");
    assert!(credential.evidence_json.contains("provider.openai.default"));
    assert!(credential.evidence_json.contains("ZEN_AGENT_TEST_M2_READY"));
    assert!(credential.evidence_json.contains("redacted"));
    assert!(!credential.evidence_json.contains("sk-m2-runtime-secret"));
    assert_eq!(readiness.side_effects, "none");
    let after_events = service
        .session()
        .list_runtime_events_after(started.session_id.clone(), 0)
        .await?;
    assert_eq!(after_events.len(), before_events.len());
    std::env::remove_var("ZEN_AGENT_TEST_M2_READY");
    Ok(())
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn credential_secret_value_is_absent_from_runtime_events_transcript_and_readiness(
) -> Result<()> {
    let _guard = env_lock();
    std::env::set_var("ZEN_AGENT_TEST_M2_LEAK", "sk-m2-never-serialize");
    let db_url = temp_db_url("credential-secret-leak-regression");
    let pool = LocalCredentialPool::new(vec![CredentialDefinition::env(
        CredentialReference::new("provider.openai.leak")?,
        CredentialScope::Provider,
        CredentialKind::ApiKey,
        "ZEN_AGENT_TEST_M2_LEAK",
    )]);
    let service = zen_agent_app::RuntimeBuilder::sqlite_defaults()
        .with_database_url(db_url.clone())
        .with_workspace_root(unique_workspace("credential-runtime")?)
        .with_credential_pool(std::sync::Arc::new(pool))
        .build()
        .await?;
    let session = service.session().start_session().await?;
    let readiness = service
        .get_readiness(zen_agent_app::ReadinessRequest {
            session_id: Some(session.session_id.clone()),
            ..zen_agent_app::ReadinessRequest::default()
        })
        .await?;
    let diagnostics = service
        .session()
        .inspect_session(session.session_id.clone(), 0, 50)
        .await?;
    let transcript = service
        .session()
        .get_session_transcript(session.session_id.clone())
        .await?;

    let observed = serde_json::json!({
        "readiness": readiness.checks.iter().map(|check| &check.evidence_json).collect::<Vec<_>>(),
        "runtime_events": diagnostics.runtime_events.iter().map(|event| &event.payload_json).collect::<Vec<_>>(),
        "transcript": transcript.items.iter().map(|item| &item.text).collect::<Vec<_>>(),
    })
    .to_string();

    assert!(observed.contains("ZEN_AGENT_TEST_M2_LEAK"));
    assert!(observed.contains("redacted"));
    assert!(!observed.contains("sk-m2-never-serialize"));
    std::env::remove_var("ZEN_AGENT_TEST_M2_LEAK");
    Ok(())
}

#[tokio::test]
async fn readiness_dry_run_does_not_create_tasks_approvals_tool_calls_or_budget_charges(
) -> anyhow::Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let before_session = service
        .session()
        .get_session(started.session_id.clone())
        .await?
        .expect("session before readiness");
    let before_tasks = service.task().list_tasks().await?;
    let before_budget = service
        .session()
        .get_session_budget_usage(started.session_id.clone())
        .await?;
    let before_approvals = service.task().list_remembered_approvals().await?;

    let snapshot = service
        .get_readiness(zen_agent_app::ReadinessRequest {
            session_id: Some(started.session_id.clone()),
            prompt_text: Some("tool:native.shell.run {\"command\":\"echo hello\"}".to_owned()),
            skill_names: vec!["skill.safe-execution".to_owned()],
            ..zen_agent_app::ReadinessRequest::default()
        })
        .await?;

    let after_session = service
        .session()
        .get_session(started.session_id.clone())
        .await?
        .expect("session after readiness");
    let after_tasks = service.task().list_tasks().await?;
    let after_budget = service
        .session()
        .get_session_budget_usage(started.session_id.clone())
        .await?;
    let after_approvals = service.task().list_remembered_approvals().await?;

    assert_eq!(snapshot.side_effects, "none");
    assert!(snapshot
        .checks
        .iter()
        .any(|check| check.check_id == "provider.capabilities"));
    assert!(snapshot
        .checks
        .iter()
        .any(|check| check.check_id == "credential.metadata"));
    assert!(snapshot
        .checks
        .iter()
        .any(|check| check.check_id == "tools.visibility"));
    assert!(snapshot
        .checks
        .iter()
        .any(|check| check.check_id == "skills.requested"));
    assert!(snapshot
        .checks
        .iter()
        .any(|check| check.check_id == "prompt.context"));
    assert!(snapshot
        .checks
        .iter()
        .any(|check| check.check_id == "policy.sandbox_budget"));
    assert_eq!(
        before_session.runtime_event_count,
        after_session.runtime_event_count
    );
    assert_eq!(
        before_session.last_event_type,
        after_session.last_event_type
    );
    assert_eq!(before_tasks.len(), after_tasks.len());
    assert_eq!(
        before_budget.consumed_tool_units,
        after_budget.consumed_tool_units
    );
    assert_eq!(before_approvals.len(), after_approvals.len());
    Ok(())
}

#[tokio::test]
async fn readiness_mcp_static_check_reads_config_without_starting_external_processes(
) -> anyhow::Result<()> {
    let workspace = unique_workspace("mcp-static-readiness")?;
    let mcp_dir = workspace.join(".zen-agent").join("mcp");
    std::fs::create_dir_all(&mcp_dir)?;
    std::fs::write(
        mcp_dir.join("docs.toml"),
        r#"
server_id = "docs"
display_name = "Docs Server"
enabled = true
transport = "stdio"
command = "node"
args = ["server.js"]
env_keys = ["DOCS_TOKEN"]
timeout_secs = 8
startup_policy = "manual"
read_only = true
"#,
    )?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace)
        .build_app()
        .await?;

    let snapshot = service
        .get_readiness(zen_agent_app::ReadinessRequest {
            prompt_text: Some("mcp config static check".to_owned()),
            ..zen_agent_app::ReadinessRequest::default()
        })
        .await?;

    let mcp = snapshot
        .checks
        .iter()
        .find(|check| check.check_id == "mcp.static_config")
        .expect("mcp static check exists");

    assert_eq!(snapshot.side_effects, "none");
    assert_eq!(mcp.reason_code, "readiness.mcp.trust_blocked");
    assert!(mcp.evidence_json.contains("\"mcp_config_count\":1"));
    assert!(mcp.evidence_json.contains("\"mcp_enabled_count\":1"));
    assert!(mcp.evidence_json.contains("docs:trust_blocked"));
    Ok(())
}

#[tokio::test]
async fn mcp_static_readiness_maps_config_and_trust_to_per_server_evidence() -> Result<()> {
    let workspace = unique_workspace("mcp-v065-readiness")?;
    let mcp_dir = workspace.join(".zen-agent").join("mcp");
    std::fs::create_dir_all(&mcp_dir)?;
    std::fs::write(
        mcp_dir.join("docs.toml"),
        r#"
server_id = "docs"
display_name = "Docs Server"
enabled = true
transport = "stdio"
command = "node"
args = ["server.js"]
working_dir = "."
env_keys = ["DOCS_TOKEN"]
timeout_secs = 8
startup_policy = "manual"
allowed_tool_name_prefixes = ["search_"]
allowed_resource_uri_prefixes = ["file:///"]
read_only = true
"#,
    )?;

    let database_url = temp_db_url("mcp-v065-readiness");
    let store = SqliteRuntimeStateStore::connect(&database_url).await?;
    store
        .upsert_trust_policy(mcp_trust_policy(
            "00000000-0000-0000-0000-000000000671",
            "mcp.docs",
            ExternalSourceTrustReadinessState::Trusted,
        )?)
        .await?;
    let service = build_test_app_with_database_url_workspace_root_and_chat_model(
        &database_url,
        workspace,
        StubChatModel,
    )
    .await?;
    let readiness = service
        .get_readiness(zen_agent_app::ReadinessRequest::default())
        .await?;

    let mcp = readiness
        .checks
        .iter()
        .find(|check| check.check_id == "mcp.static_config")
        .expect("mcp readiness");
    assert_eq!(mcp.reason_code, "readiness.mcp.static_ready");
    assert!(mcp.evidence_json.contains("\"server_id\":\"docs\""));
    assert!(mcp.evidence_json.contains("\"state\":\"catalog_visible\""));
    assert!(mcp
        .evidence_json
        .contains("\"credential_refs\":[\"env:DOCS_TOKEN\"]"));
    assert!(mcp.evidence_json.contains("\"transport\":\"stdio\""));
    assert!(mcp.evidence_json.contains("\"read_only\":true"));
    assert!(!mcp.evidence_json.contains("DOCS_TOKEN_VALUE"));
    Ok(())
}

#[tokio::test]
async fn readiness_accepts_mcp_http_config_without_connecting_endpoint() -> Result<()> {
    let workspace = unique_workspace("mcp-http-static-readiness")?;
    let mcp_dir = workspace.join(".zen-agent").join("mcp");
    std::fs::create_dir_all(&mcp_dir)?;
    std::fs::write(
        mcp_dir.join("docs-http.toml"),
        r#"
server_id = "docs_http"
display_name = "Docs HTTP"
enabled = true
transport = "http"
endpoint_url = "https://mcp.example.test/rpc"
timeout_secs = 8
connect_timeout_secs = 3
request_timeout_secs = 8
max_response_bytes = 65536
startup_policy = "manual"
allowed_tool_name_prefixes = ["search_"]
allowed_resource_uri_prefixes = ["https://mcp.example.test/resources/"]
read_only = true
[[credentials]]
credential_ref = "credential.mcp.docs"
env_key = "ZEN_AGENT_MCP_DOCS_TOKEN"
[[header_bindings]]
name = "Authorization"
credential_ref = "credential.mcp.docs"
value_format = "bearer"
"#,
    )?;

    let database_url = temp_db_url("mcp-http-static-readiness");
    let store = SqliteRuntimeStateStore::connect(&database_url).await?;
    store
        .upsert_trust_policy(mcp_trust_policy_with_transport(
            "00000000-0000-0000-0000-000000000711",
            "mcp.docs_http",
            SourceTransport::Http,
            true,
            ExternalSourceTrustReadinessState::Trusted,
        )?)
        .await?;

    let service = build_test_app_with_database_url_workspace_root_and_chat_model(
        &database_url,
        workspace,
        StubChatModel,
    )
    .await?;

    let before_events = service
        .session()
        .list_runtime_events_after("missing".to_owned(), 0)
        .await;
    let readiness = service
        .get_readiness(zen_agent_app::ReadinessRequest::default())
        .await?;

    let mcp = readiness
        .checks
        .iter()
        .find(|check| check.check_id == "mcp.static_config")
        .expect("mcp readiness");

    assert_eq!(readiness.side_effects, "none");
    assert_eq!(mcp.reason_code, "readiness.mcp.static_ready");
    assert!(mcp.evidence_json.contains("\"transport\":\"http\""));
    assert!(mcp.evidence_json.contains("docs_http"));
    assert!(mcp.evidence_json.contains("credential.mcp.docs"));
    assert!(!mcp.evidence_json.contains("sk-live-secret"));
    assert!(before_events.is_err() || readiness.side_effects == "none");
    Ok(())
}

#[tokio::test]
async fn readiness_does_not_use_mcp_routing_client_for_http_liveness() -> Result<()> {
    let workspace = unique_workspace("mcp-http-readiness-no-connect")?;
    let mcp_dir = workspace.join(".zen-agent").join("mcp");
    std::fs::create_dir_all(&mcp_dir)?;
    std::fs::write(
        mcp_dir.join("docs-http.toml"),
        r#"
server_id = "docs_http"
display_name = "Docs HTTP"
enabled = true
transport = "http"
endpoint_url = "http://localhost:9/rpc"
allow_localhost = true
timeout_secs = 8
connect_timeout_secs = 1
request_timeout_secs = 1
max_response_bytes = 65536
startup_policy = "manual"
read_only = true
[[credentials]]
credential_ref = "credential.mcp.docs"
env_key = "ZEN_AGENT_MCP_DOCS_TOKEN"
[[header_bindings]]
name = "Authorization"
credential_ref = "credential.mcp.docs"
value_format = "bearer"
"#,
    )?;
    let database_url = temp_db_url("mcp-http-readiness-no-connect");
    let store = SqliteRuntimeStateStore::connect(&database_url).await?;
    store
        .upsert_trust_policy(mcp_trust_policy_with_transport(
            "00000000-0000-0000-0000-000000000724",
            "mcp.docs_http",
            SourceTransport::Http,
            true,
            ExternalSourceTrustReadinessState::Trusted,
        )?)
        .await?;

    let service = build_test_app_with_database_url_workspace_root_and_chat_model(
        &database_url,
        workspace,
        StubChatModel,
    )
    .await?;
    let readiness = service
        .get_readiness(zen_agent_app::ReadinessRequest::default())
        .await?;
    let mcp = readiness
        .checks
        .iter()
        .find(|check| check.check_id == "mcp.static_config")
        .expect("mcp static check");
    assert_eq!(readiness.side_effects, "none");
    assert_eq!(mcp.reason_code, "readiness.mcp.static_ready");
    assert!(mcp.evidence_json.contains("\"transport\":\"http\""));
    Ok(())
}

#[tokio::test]
async fn readiness_reports_external_source_trust_without_runtime_side_effects() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let session = service.session().start_session().await?;
    let before_events = service
        .session()
        .list_runtime_events_after(session.session_id.clone(), 0)
        .await?;

    let readiness = service
        .get_readiness(zen_agent_app::ReadinessRequest {
            session_id: Some(session.session_id.clone()),
            ..zen_agent_app::ReadinessRequest::default()
        })
        .await?;
    let trust = readiness
        .checks
        .iter()
        .find(|check| check.check_id == "external_source_trust.policy")
        .expect("trust policy readiness");

    assert_eq!(trust.category, "policy");
    assert!(trust.evidence_json.contains("\"side_effects\":\"none\""));
    assert!(trust.evidence_json.contains("provider.default"));
    let after_events = service
        .session()
        .list_runtime_events_after(session.session_id.clone(), 0)
        .await?;
    assert_eq!(after_events.len(), before_events.len());
    Ok(())
}

#[tokio::test]
async fn readiness_includes_hook_lifecycle_check_without_side_effects() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;

    let readiness = service
        .get_readiness(zen_agent_app::ReadinessRequest::default())
        .await?;

    let hook = readiness
        .checks
        .iter()
        .find(|check| check.check_id == "hook.lifecycle")
        .expect("hook lifecycle readiness check");
    assert_eq!(hook.category, "hook");
    assert_eq!(hook.reason_code, "readiness.hook.none_configured");
    assert_eq!(readiness.side_effects, "none");
    assert!(hook.evidence_json.contains("\"side_effects\":\"none\""));
    assert!(hook.evidence_json.contains("inspect_only"));
    assert!(!hook.evidence_json.contains("sk-live-secret"));
    Ok(())
}

#[tokio::test]
async fn mcp_static_readiness_includes_trust_policy_state_for_configured_sources() -> Result<()> {
    let workspace = unique_workspace("mcp-trust-readiness")?;
    let mcp_dir = workspace.join(".zen-agent").join("mcp");
    std::fs::create_dir_all(&mcp_dir)?;
    std::fs::write(
        mcp_dir.join("docs.toml"),
        r#"
server_id = "docs"
display_name = "Docs Server"
enabled = true
transport = "stdio"
command = "node"
args = ["server.js"]
env_keys = ["DOCS_TOKEN"]
timeout_secs = 8
startup_policy = "manual"
read_only = true
"#,
    )?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace)
        .build_app()
        .await?;

    let readiness = service
        .get_readiness(zen_agent_app::ReadinessRequest::default())
        .await?;
    let mcp = readiness
        .checks
        .iter()
        .find(|check| check.check_id == "mcp.static_config")
        .expect("mcp readiness");
    let trust = readiness
        .checks
        .iter()
        .find(|check| check.check_id == "external_source_trust.policy")
        .expect("trust readiness");

    assert_eq!(mcp.reason_code, "readiness.mcp.trust_blocked");
    assert!(mcp.evidence_json.contains("docs:trust_blocked"));
    assert!(mcp.evidence_json.contains("mcp.docs"));
    assert!(trust.evidence_json.contains("mcp.docs"));
    assert!(trust.evidence_json.contains("stdio"));
    Ok(())
}

#[tokio::test]
async fn diagnostics_reports_mcp_runtime_surface() -> anyhow::Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(unique_workspace("mcp-runtime-diagnostics")?)
        .build_fake_mcp_runtime()
        .await?;

    let diagnostics = service.diagnostics().inspect_tool_diagnostics().await?;
    let mcp = diagnostics.mcp_runtime.expect("mcp diagnostics");

    assert_eq!(mcp.configured_server_count, 1);
    assert_eq!(mcp.active_connection_count, 1);
    assert_eq!(mcp.degraded_connection_count, 0);
    assert_eq!(mcp.servers[0].server_id, "docs");
    assert_eq!(mcp.servers[0].catalog_state, "catalog_visible");
    assert!(mcp.servers[0].read_only);
    assert!(mcp.servers[0].conflict_owners.is_empty());
    assert_eq!(mcp.servers[0].tool_count, 1);
    assert_eq!(mcp.latest_resource_read, None);
    assert_eq!(mcp.latest_tool_invoke, None);
    Ok(())
}

#[tokio::test]
async fn local_ecosystem_includes_latest_blocked_stdio_check_evidence() -> anyhow::Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(unique_workspace("mcp-operator-ecosystem-evidence")?)
        .build_mcp_operator()
        .await?;

    let evidence = service
        .diagnostics()
        .check_mcp_server_for_operator("docs")
        .await?;
    let diagnostics = service.diagnostics().inspect_tool_diagnostics().await?;
    let mcp = diagnostics.mcp_runtime.expect("mcp diagnostics");
    let docs = mcp
        .servers
        .iter()
        .find(|server| server.server_id == "docs")
        .expect("docs server diagnostics");

    assert_eq!(
        docs.latest_check_reason_code.as_deref(),
        Some("mcp.stdio_session_context_required")
    );
    assert_eq!(
        docs.latest_check_checked_at.as_deref(),
        Some(evidence.checked_at.as_str())
    );
    assert_eq!(evidence.runtime_state, "blocked");
    assert_eq!(docs.connection_state, "blocked");
    Ok(())
}

#[tokio::test]
async fn session_diagnostics_include_latest_executable_lifecycle_transition() -> anyhow::Result<()>
{
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_local_plugin_catalog()
        .await?;
    service
        .extensions()
        .degrade_executable_source(
            "plugin.local".to_owned(),
            "plugin.local.echo".to_owned(),
            "runtime probe failed".to_owned(),
        )
        .await?;
    let started = service.session().start_session().await?;

    let diagnostics = service
        .session()
        .inspect_session(started.session_id, 0, 32)
        .await?;
    let ecosystem = diagnostics
        .local_ecosystem
        .expect("local ecosystem diagnostics");
    let source = ecosystem
        .sources
        .iter()
        .find(|source| source.source_id == "plugin.local.echo")
        .expect("plugin executable source");

    assert_eq!(source.lifecycle_state.as_deref(), Some("degraded"));
    assert!(source.recoverable);
    assert_eq!(source.rollback_posture, "recoverable");
    assert_eq!(
        source.latest_evidence.as_deref(),
        Some("executable_source.lifecycle.runtime_degraded")
    );
    assert_eq!(source.next_actions, vec!["recover".to_owned()]);
    Ok(())
}

#[tokio::test]
async fn inspection_rejects_projection_without_events() -> Result<()> {
    check_unreadable_projection(None).await
}

#[tokio::test]
async fn inspection_rejects_malformed_projection_fields() -> Result<()> {
    for column in ["projection_id", "created_at", "updated_at"] {
        check_unreadable_projection(Some(column)).await?;
    }
    Ok(())
}

async fn check_unreadable_projection(corrupt_column: Option<&str>) -> Result<()> {
    use sqlx::Connection;
    use zen_agent_ports::RuntimeEventStorePort;

    let url = temp_db_url("projection-inspection");
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&url)
        .with_workspace_root(unique_workspace("projection-inspection")?)
        .build_memory_aware()
        .await?;
    let started = app.session().start_session().await?;
    let sid = started.session_id;
    let id = SessionId(Uuid::parse_str(&sid)?);
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    let mut observer = sqlx::SqliteConnection::connect(&url).await?;
    if corrupt_column.is_none() {
        // start_session normally persists one event. Model a projection with no source left.
        sqlx::query("DELETE FROM runtime_events WHERE session_id = ?")
            .bind(&sid)
            .execute(&mut observer)
            .await?;
        assert_eq!(
            store.summarize_session_events(&id).await?.last_sequence_no,
            None
        );
    }
    store
        .upsert_latest_session_projection(
            zen_agent_domain::SessionContextProjectionRecord::new_for_compression(
                id,
                started.workspace_id.clone(),
                1,
                1,
                1,
                "threshold_exceeded".into(),
                "PRIVATE_INVALID_PROJECTION".into(),
                OffsetDateTime::now_utc(),
            ),
        )
        .await?;
    if let Some(column) = corrupt_column {
        sqlx::query(&format!(
            "UPDATE session_context_projections SET {column} = 'invalid' WHERE session_id = ?"
        ))
        .bind(&sid)
        .execute(&mut observer)
        .await?;
    }
    let snapshot = app.session().inspect_session(sid.clone(), 0, 100).await?;
    assert_eq!(
        snapshot.latest_compression_summary.as_deref(),
        Some("projection=degraded")
    );
    for mode in [
        FrontierRuntimeMode::Legacy,
        FrontierRuntimeMode::Shadow,
        FrontierRuntimeMode::Bounded,
    ] {
        app.upsert_workspace_frontier_runtime_policy_override(
            started.workspace_id.clone(),
            zen_agent_domain::FrontierRuntimePolicyOverride { mode },
            "operator:read-only".into(),
        )
        .await?;
        let preview = app
            .build_prompt_context_snapshot_for_test(sid.clone(), "next")
            .await?;
        assert_eq!(preview.session_prompt_context.projection_source, "degraded");
        assert!(!preview
            .messages
            .iter()
            .any(|m| m.content.contains("PRIVATE_INVALID_PROJECTION")));
    }
    Ok(())
}

#[tokio::test]
async fn inspection_rejects_storage_failure_instead_of_reporting_corruption() -> Result<()> {
    use sqlx::Connection;
    let url = temp_db_url("projection-unavailable");
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&url)
        .with_workspace_root(unique_workspace("projection-unavailable")?)
        .build_memory_aware()
        .await?;
    let sid = app.session().start_session().await?.session_id;
    let mut observer = sqlx::SqliteConnection::connect(&url).await?;
    sqlx::query("ALTER TABLE session_context_projections RENAME TO unavailable_projections")
        .execute(&mut observer)
        .await?;
    assert!(app
        .session()
        .inspect_session(sid.clone(), 0, 100)
        .await
        .is_err());
    assert!(app
        .build_prompt_context_snapshot_for_test(sid, "next")
        .await
        .is_err());
    Ok(())
}

#[tokio::test]
async fn readiness_preserves_next_request() -> Result<()> {
    use sqlx::Connection;
    use zen_agent_ports::RuntimeEventStorePort;

    // A second, pinned SQLite connection observes even a same-count UPDATE
    // or a write that was later undone by another committed transaction.
    async fn revision(observer: &mut sqlx::SqliteConnection) -> Result<i64> {
        Ok(sqlx::query_scalar("PRAGMA data_version")
            .fetch_one(observer)
            .await?)
    }

    let workspace = unique_workspace("readiness-read-only")?;
    for mode in [
        FrontierRuntimeMode::Bounded,
        FrontierRuntimeMode::Legacy,
        FrontierRuntimeMode::Shadow,
    ] {
        let mut control = None;
        for reads in [0, 1, 3] {
            let url = temp_db_url("read-only");
            let app = zen_agent_app::RuntimeTestBuilder::sqlite()
                .with_database_url(&url)
                .with_workspace_root(workspace.clone())
                .build_memory_aware()
                .await?;
            let started = app.session().start_session().await?;
            let sid = started.session_id;
            let id = SessionId(Uuid::parse_str(&sid)?);
            if mode != FrontierRuntimeMode::Bounded {
                app.upsert_workspace_frontier_runtime_policy_override(
                    started.workspace_id.clone(),
                    zen_agent_domain::FrontierRuntimePolicyOverride { mode },
                    "operator:read-only".into(),
                )
                .await?;
            }
            for prompt in [
                format!("{} KEEP_THIS_MARKER", "x".repeat(175)),
                "two".into(),
                "three".into(),
            ] {
                app.submit_prompt_and_capture_messages(sid.clone(), prompt)
                    .await?;
            }
            let store = SqliteRuntimeStateStore::connect(&url).await?;
            let mut observer = sqlx::SqliteConnection::connect(&url).await?;
            let before = revision(&mut observer).await?;
            let requests = app.captured_requests_for_test().len();
            let readiness = || {
                app.get_readiness(zen_agent_app::ReadinessRequest {
                    session_id: Some(sid.clone()),
                    prompt_text: Some("four".into()),
                    ..Default::default()
                })
            };
            for _ in 0..reads {
                let snapshot = readiness().await?;
                assert_eq!(
                    revision(&mut observer).await?,
                    before,
                    "{mode:?} readiness wrote to SQLite"
                );
                let prompt = snapshot
                    .checks
                    .iter()
                    .find(|c| c.check_id == "prompt.context")
                    .unwrap();
                let evidence: serde_json::Value = serde_json::from_str(&prompt.evidence_json)?;
                assert_eq!(
                    evidence["used_compressed_projection"],
                    mode != FrontierRuntimeMode::Bounded
                );
                app.session().inspect_session(sid.clone(), 0, 100).await?;
                let preview = app
                    .build_prompt_context_snapshot_for_test(sid.clone(), "four")
                    .await?;
                assert_eq!(preview.prompt_trace.frontier_effective_mode, mode.as_str());
                assert_eq!(preview.prompt_trace.frontier_cas_count, 0);
                assert!(preview.session_prompt_context.frontier_invocation.is_none());
                assert_eq!(
                    revision(&mut observer).await?,
                    before,
                    "{mode:?} inspection wrote to SQLite"
                );
                assert_eq!(app.captured_requests_for_test().len(), requests);
            }
            app.submit_prompt_and_capture_messages(sid.clone(), "four".into())
                .await?;
            let request = app.captured_requests_for_test().pop().expect("fourth turn");
            assert!(request.messages.last().is_some_and(|m| m.content == "four"));
            if mode == FrontierRuntimeMode::Bounded {
                assert!(request
                    .messages
                    .iter()
                    .any(|m| m.content.contains("KEEP_THIS_MARKER")));
            }
            let events = store
                .list_session_events_by_kinds(&id, &["ContextSignalEmitted"])
                .await?;
            let signal: ContextSignalEmittedPayload =
                serde_json::from_str(&events.last().unwrap().payload_json)?;
            let observed = (request, signal.budget_envelope, signal.used_context_units);
            if let Some(expected) = control.as_ref() {
                assert!(
                    expected == &observed,
                    "{mode:?} inspection changed the fourth request or budget"
                );
            } else {
                control = Some(observed);
            }

            if reads == 1 {
                store
                    .upsert_latest_session_projection(
                        zen_agent_domain::SessionContextProjectionRecord::new_for_compression(
                            id,
                            started.workspace_id,
                            1,
                            1,
                            1,
                            "deterministic_frontier_v1".into(),
                            "PRIVATE_CORRUPT_PROJECTION".into(),
                            OffsetDateTime::now_utc(),
                        ),
                    )
                    .await?;
                let damaged = revision(&mut observer).await?;
                let snapshot = readiness().await?;
                let prompt = snapshot
                    .checks
                    .iter()
                    .find(|c| c.check_id == "prompt.context")
                    .unwrap();
                assert_eq!(prompt.state, "warning");
                assert!(prompt.evidence_json.contains("projection=degraded"));
                assert!(!prompt.evidence_json.contains("PRIVATE_CORRUPT_PROJECTION"));
                let preview = app
                    .build_prompt_context_snapshot_for_test(sid.clone(), "four")
                    .await?;
                assert_eq!(preview.session_prompt_context.projection_source, "degraded");
                assert!(!preview
                    .messages
                    .iter()
                    .any(|m| m.content.contains("PRIVATE_CORRUPT_PROJECTION")));
                assert_eq!(revision(&mut observer).await?, damaged);
            }
            if reads == 3 && mode == FrontierRuntimeMode::Bounded {
                sqlx::query("UPDATE sessions SET session_kind = 'subagent' WHERE session_id = ?")
                    .bind(&sid)
                    .execute(&mut observer)
                    .await?;
                assert!(app
                    .build_prompt_context_snapshot_for_test(sid, "four")
                    .await
                    .is_err());
            }
        }
    }
    Ok(())
}

#[tokio::test]
async fn readiness_prompt_context_reports_compression_checkpoint_and_retry_evidence() -> Result<()>
{
    let db_url = temp_db_url("m3-readiness-compression-evidence");
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        // Warm a checkpoint through an authorized submission, before inspection.
        .with_frontier_release_default(FrontierRuntimeMode::Legacy)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    for turn in 0..6 {
        service
            .session()
            .submit_prompt(
                started.session_id.clone(),
                format!("turn-{turn} repeated context"),
            )
            .await?;
    }

    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let checkpoint = store
        .get_latest_compaction_checkpoint(&SessionId(Uuid::parse_str(&started.session_id)?))
        .await?
        .expect("checkpoint from submit");
    let snapshot = service
        .get_readiness(zen_agent_app::ReadinessRequest {
            session_id: Some(started.session_id.clone()),
            prompt_text: Some("continue".to_owned()),
            ..Default::default()
        })
        .await?;

    let prompt = snapshot
        .checks
        .iter()
        .find(|check| check.check_id == "prompt.context")
        .expect("prompt context check");
    let evidence: serde_json::Value = serde_json::from_str(&prompt.evidence_json)?;

    assert_eq!(
        evidence["compression_layer"],
        checkpoint.evidence.layer.as_str()
    );
    assert_eq!(
        evidence["latest_checkpoint_id"],
        checkpoint.evidence.checkpoint_id.0.to_string()
    );
    assert!(evidence["checkpoint_gap"].as_i64().is_some());
    assert!(evidence["microcompact_available"].as_bool().is_some());
    assert_eq!(evidence["reactive_retry_available"], true);
    assert!(evidence["input_units"].as_u64().is_some());
    assert!(evidence["projected_output_units"].as_u64().is_some());
    assert_eq!(snapshot.side_effects, "none");
    Ok(())
}

#[tokio::test]
async fn readiness_reports_shell_classifier_warning() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;

    let snapshot = service
        .get_readiness(zen_agent_app::ReadinessRequest {
            shell_command: Some("vim Cargo.toml".to_owned()),
            ..Default::default()
        })
        .await?;

    let shell = snapshot
        .checks
        .iter()
        .find(|check| check.check_id == "shell.path_hardening")
        .expect("shell readiness check");
    assert_eq!(shell.state, "warning");
    assert_eq!(shell.reason_code, "readiness.shell.interactive_suspected");
    Ok(())
}

#[tokio::test]
async fn readiness_blocks_sensitive_path_preview_without_side_effects() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;

    let snapshot = service
        .get_readiness(zen_agent_app::ReadinessRequest {
            path: Some(".env".to_owned()),
            ..Default::default()
        })
        .await?;

    let path = snapshot
        .checks
        .iter()
        .find(|check| check.check_id == "path.safety")
        .expect("path readiness check");
    assert_eq!(path.state, "blocked");
    assert_eq!(path.reason_code, "readiness.path.sensitive_path");
    assert_eq!(snapshot.side_effects, "none");
    Ok(())
}

#[tokio::test]
async fn readiness_reports_provider_capabilities_without_calling_model() -> Result<()> {
    let calls = Arc::new(AtomicUsize::new(0));
    let db_url = temp_db_url("readiness-provider-ready");
    let service = build_test_app_with_database_url_and_chat_model(
        &db_url,
        MetadataTestModel {
            provider: "test-provider".to_owned(),
            model: "test-model".to_owned(),
            supports_tools: true,
            streaming_state: "supported".to_owned(),
            streaming_unsupported_reason: None,
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
            max_context_units: Some(4096),
            calls: calls.clone(),
        },
    )
    .await?;

    let snapshot = service
        .get_readiness(zen_agent_app::ReadinessRequest {
            prompt_text: Some("hello readiness".to_owned()),
            ..zen_agent_app::ReadinessRequest::default()
        })
        .await?;

    let provider = snapshot
        .checks
        .iter()
        .find(|check| check.check_id == "provider.capabilities")
        .expect("provider check");
    assert_eq!(provider.category, "provider");
    assert_eq!(provider.state, "ready");
    assert_eq!(provider.reason_code, "readiness.provider.ready");
    assert!(provider
        .evidence_json
        .contains("\"provider\":\"test-provider\""));
    assert!(provider.evidence_json.contains("\"model\":\"test-model\""));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    Ok(())
}

#[tokio::test]
async fn readiness_blocks_tool_prompt_when_model_tool_calls_are_unsupported() -> Result<()> {
    let calls = Arc::new(AtomicUsize::new(0));
    let db_url = temp_db_url("readiness-provider-no-tools");
    let service = build_test_app_with_database_url_and_chat_model(
        &db_url,
        MetadataTestModel {
            provider: "test-provider".to_owned(),
            model: "tool-less-model".to_owned(),
            supports_tools: false,
            streaming_state: "supported".to_owned(),
            streaming_unsupported_reason: None,
            tool_calls_state: "unsupported".to_owned(),
            tool_calls_unsupported_reason: Some("model_unsupported".to_owned()),
            max_context_units: Some(4096),
            calls: calls.clone(),
        },
    )
    .await?;

    let snapshot = service
        .get_readiness(zen_agent_app::ReadinessRequest {
            prompt_text: Some("tool:native.echo {\"text\":\"hello\"}".to_owned()),
            ..zen_agent_app::ReadinessRequest::default()
        })
        .await?;

    assert_eq!(snapshot.overall_state, "blocked");
    let provider = snapshot
        .checks
        .iter()
        .find(|check| check.check_id == "provider.capabilities")
        .expect("provider check");
    assert_eq!(provider.state, "blocked");
    assert_eq!(
        provider.reason_code,
        "readiness.provider.tool_calls_unsupported"
    );
    assert!(provider
        .evidence_json
        .contains("\"tool_prompt_requested\":true"));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    Ok(())
}

#[tokio::test]
async fn provider_cost_unknown_evidence_does_not_charge_budget_or_fail_prompt() -> Result<()> {
    let db_url = temp_db_url("provider-cost-unknown");
    let service =
        build_test_app_with_database_url_and_chat_model(&db_url, ProviderUsageStreamingModel)
            .await?;
    let started = service.session().start_session().await?;

    let reply = service
        .session()
        .submit_prompt(started.session_id.clone(), "stream usage".to_owned())
        .await?;
    let events = service
        .session()
        .list_runtime_events_after(started.session_id.clone(), 0)
        .await?;
    let diagnostics = service
        .session()
        .inspect_session(started.session_id.clone(), 0, 32)
        .await?;

    assert_eq!(reply.assistant_text, "provider-cost-ok");
    let cost = events
        .iter()
        .find(|event| event.event_kind == "ProviderCostEstimated")
        .expect("provider cost event");
    assert!(cost.payload_json.contains("\"state\":\"cost_unknown\""));
    assert!(cost
        .payload_json
        .contains("\"reason\":\"provider_cost_catalog_unavailable\""));
    assert!(events
        .iter()
        .any(|event| event.event_kind == "ProviderUsageRecorded"));
    assert!(!events
        .iter()
        .any(|event| event.event_kind == "BudgetCharged"));
    assert_eq!(
        diagnostics.latest_streaming_event_type.as_deref(),
        Some("TaskStateChanged")
    );
    assert_eq!(diagnostics.latest_thinking_delta_count, Some(1));
    assert_eq!(
        diagnostics.latest_thinking_event_summary.as_deref(),
        Some("thinking_deltas=1 latest_delta_index=0")
    );
    assert_eq!(
        diagnostics.latest_provider_usage_summary.as_deref(),
        Some("provider_usage_recorded")
    );
    let usage_summary = diagnostics
        .latest_provider_usage_summary
        .as_deref()
        .unwrap_or_default();
    assert!(!usage_summary.contains("cost-test"));
    assert!(!usage_summary.contains("stream-model"));
    assert!(!usage_summary.contains("input=11"));
    assert!(!usage_summary.contains("total=18"));
    assert_eq!(
        diagnostics.latest_provider_cost_summary.as_deref(),
        Some(
            "cost-test/stream-model state=cost_unknown currency=unknown total_microunits=unknown reason=provider_cost_catalog_unavailable"
        )
    );
    Ok(())
}

#[tokio::test]
async fn context_pressure_uses_latest_provider_usage_as_post_call_calibration_evidence(
) -> Result<()> {
    let db_url = temp_db_url("provider-usage-calibration");
    let service =
        build_test_app_with_database_url_and_chat_model(&db_url, ProviderUsageStreamingModel)
            .await?;
    let started = service.session().start_session().await?;

    service
        .session()
        .submit_prompt(started.session_id.clone(), "first usage turn".to_owned())
        .await?;
    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "second calibrated turn".to_owned(),
        )
        .await?;

    let events = service
        .session()
        .list_runtime_events_after(started.session_id.clone(), 0)
        .await?;
    let second_context = events
        .iter()
        .rev()
        .find(|event| event.event_kind == "ContextSignalEmitted")
        .expect("latest context signal");

    assert!(second_context
        .payload_json
        .contains("\"calibration_source\":\"latest_provider_usage_observation\""));
    assert!(second_context
        .payload_json
        .contains("\"pressure_source\":\"provider_metadata_estimate\""));
    assert!(second_context
        .payload_json
        .contains("\"pressure_source_legacy_alias\":\"estimate_provider_metadata\""));
    assert!(!second_context.payload_json.contains("provider=cost-test"));
    assert!(!second_context.payload_json.contains("model=stream-model"));
    assert!(!second_context.payload_json.contains("total=18"));
    Ok(())
}

#[tokio::test]
async fn previous_provider_usage_does_not_replace_current_request_pressure() -> Result<()> {
    let db_url = temp_db_url("current-request-pressure");
    let service =
        build_test_app_with_database_url_and_chat_model(&db_url, HighProviderUsageStreamingModel)
            .await?;
    let started = service.session().start_session().await?;

    service
        .session()
        .submit_prompt(started.session_id.clone(), "one".to_owned())
        .await?;
    service
        .session()
        .submit_prompt(started.session_id.clone(), "tiny".to_owned())
        .await?;

    let events = service
        .session()
        .list_runtime_events_after(started.session_id.clone(), 0)
        .await?;
    let second_context = events
        .iter()
        .rev()
        .find(|event| event.event_kind == "ContextSignalEmitted")
        .expect("latest context signal");
    let payload: serde_json::Value = serde_json::from_str(&second_context.payload_json)?;

    assert!(payload["used_context_units"].as_u64().unwrap_or(u64::MAX) < 1_800);
    assert_eq!(
        payload["current_estimated_input_units"],
        payload["used_context_units"]
    );
    assert_eq!(payload["estimator_revision"], 1);
    assert!(payload.get("budget_envelope").is_some());

    let diagnostics = service
        .session()
        .inspect_session(started.session_id, 0, 64)
        .await?;
    assert_eq!(
        diagnostics.latest_context_current_estimated_input_units,
        diagnostics.latest_context_used_units
    );
    assert_eq!(diagnostics.latest_context_estimator_revision, Some(1));
    assert!(diagnostics.latest_context_budget_envelope.is_some());
    Ok(())
}

#[tokio::test]
async fn inspect_session_surfaces_context_pressure_source_and_calibration() -> Result<()> {
    let db_url = temp_db_url("pressure-source-diagnostics");
    let service =
        build_test_app_with_database_url_and_chat_model(&db_url, ProviderUsageStreamingModel)
            .await?;
    let started = service.session().start_session().await?;

    service
        .session()
        .submit_prompt(started.session_id.clone(), "first usage turn".to_owned())
        .await?;
    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "second calibrated turn".to_owned(),
        )
        .await?;

    let diagnostics = service
        .session()
        .inspect_session(started.session_id, 0, 64)
        .await?;

    assert_eq!(
        diagnostics.latest_context_pressure_source.as_deref(),
        Some("provider_metadata_estimate")
    );
    assert_eq!(
        diagnostics.latest_context_calibration_source.as_deref(),
        Some("latest_provider_usage_observation")
    );
    assert_eq!(diagnostics.latest_context_degraded_reason, None);
    assert!(diagnostics.runtime_events.iter().any(|event| {
        event.event_kind == "ContextSignalEmitted"
            && event.payload_json.contains("\"pressure_source\"")
            && event.payload_json.contains("\"calibration_source\"")
    }));
    Ok(())
}

#[tokio::test]
async fn readiness_reports_default_tool_visibility_counts() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;

    let snapshot = service
        .get_readiness(zen_agent_app::ReadinessRequest::default())
        .await?;

    let tools = snapshot
        .checks
        .iter()
        .find(|check| check.check_id == "tools.visibility")
        .expect("tool readiness check");
    assert_eq!(tools.category, "tools");
    assert_eq!(tools.state, "ready");
    assert_eq!(tools.reason_code, "readiness.tools.ready");
    assert!(tools.evidence_json.contains("\"registered_tool_count\":34"));
    assert!(tools.evidence_json.contains("\"visible_tool_count\":11"));
    assert!(tools.evidence_json.contains("\"conflict_count\":0"));
    assert!(tools.evidence_json.contains("\"filesystem\""));
    Ok(())
}

#[tokio::test]
async fn readiness_skill_discovery_visibility_follows_explicit_test_gate() -> Result<()> {
    let default_app = zen_agent_app::RuntimeBuilder::sqlite_defaults()
        .build()
        .await?;
    let blocked = default_app
        .get_readiness(zen_agent_app::ReadinessRequest {
            prompt_text: Some(
                "tool:skill.preview {\"skill_name\":\"skill.safe-execution\"}".to_owned(),
            ),
            ..zen_agent_app::ReadinessRequest::default()
        })
        .await?;
    let blocked_tools = blocked
        .checks
        .iter()
        .find(|check| check.check_id == "tools.visibility")
        .expect("tool readiness check");
    assert_eq!(
        blocked_tools.reason_code,
        "readiness.tools.requested_tool_not_visible"
    );

    let enabled_app = zen_agent_app::RuntimeBuilder::sqlite_defaults()
        .with_skill_discovery_tools_enabled(true)
        .build()
        .await?;
    let ready = enabled_app
        .get_readiness(zen_agent_app::ReadinessRequest {
            prompt_text: Some(
                "tool:skill.preview {\"skill_name\":\"skill.safe-execution\"}".to_owned(),
            ),
            ..zen_agent_app::ReadinessRequest::default()
        })
        .await?;
    let ready_tools = ready
        .checks
        .iter()
        .find(|check| check.check_id == "tools.visibility")
        .expect("tool readiness check");
    assert_eq!(ready_tools.reason_code, "readiness.tools.ready");
    Ok(())
}

#[tokio::test]
async fn readiness_reports_skill_package_and_lifecycle_closure() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;

    let readiness = service
        .get_readiness(zen_agent_app::ReadinessRequest::default())
        .await?;

    let package = readiness
        .checks
        .iter()
        .find(|check| check.check_id == "skills.packages")
        .expect("skill package readiness");
    assert!(package.evidence_json.contains("package_count"));
    assert!(package.evidence_json.contains("script_warning_count"));
    assert!(package.evidence_json.contains("side_effects"));

    let lifecycle = readiness
        .checks
        .iter()
        .find(|check| check.check_id == "skills.lifecycle")
        .expect("skill lifecycle readiness");
    assert!(lifecycle.evidence_json.contains("active_version_count"));
    assert!(lifecycle
        .evidence_json
        .contains("rollback_capable_entry_count"));
    assert_eq!(readiness.side_effects, "none");
    Ok(())
}

#[tokio::test]
async fn readiness_reports_empty_local_executable_source_baseline_without_side_effects(
) -> Result<()> {
    let db_url = temp_db_url("readiness-local-executable-empty");
    let service = build_test_app_with_database_url_workspace_root_and_chat_model(
        &db_url,
        unique_workspace("readiness-local-executable-empty")?,
        StubChatModel,
    )
    .await?;

    let readiness = service
        .get_readiness(zen_agent_app::ReadinessRequest::default())
        .await?;

    let executable = readiness
        .checks
        .iter()
        .find(|check| check.check_id == "executable_sources.local")
        .expect("executable source readiness check");
    let plugins = readiness
        .checks
        .iter()
        .find(|check| check.check_id == "plugins.local")
        .expect("local plugin readiness check");
    let skills = readiness
        .checks
        .iter()
        .find(|check| check.check_id == "skills.executable")
        .expect("skill executable readiness check");

    assert_eq!(
        executable.reason_code,
        "readiness.executable_sources.none_configured"
    );
    assert_eq!(
        plugins.reason_code,
        "readiness.plugins.local_none_configured"
    );
    assert_eq!(
        skills.reason_code,
        "readiness.skills.executable_none_configured"
    );
    assert_eq!(readiness.side_effects, "none");
    assert!(executable
        .evidence_json
        .contains("\"side_effects\":\"none\""));
    assert!(skills
        .evidence_json
        .contains("\"script_presence_is_execution_permission\":false"));
    Ok(())
}

#[test]
fn readiness_tool_check_blocks_requested_conflicted_tool() {
    let check =
        zen_agent_app::build_tool_readiness_check_for_test(zen_agent_app::ToolReadinessInput {
            registered_tool_count: 1,
            visible_tool_count: 0,
            conflict_count: 1,
            toolsets: vec!["core".to_owned()],
            requested_tool_name: Some("native.echo".to_owned()),
            requested_tool_visible: false,
            requested_tool_conflicted: true,
            hidden_reason_codes: vec!["CONFLICT".to_owned()],
        });

    assert_eq!(check.state, "blocked");
    assert_eq!(
        check.reason_code,
        "readiness.tools.requested_tool_conflicted"
    );
}

#[tokio::test]
async fn readiness_blocks_missing_requested_skill_without_returning_transport_error() -> Result<()>
{
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;

    let snapshot = service
        .get_readiness(zen_agent_app::ReadinessRequest {
            skill_names: vec!["skill.missing".to_owned()],
            ..zen_agent_app::ReadinessRequest::default()
        })
        .await?;

    let skill = snapshot
        .checks
        .iter()
        .find(|check| check.check_id == "skills.requested")
        .expect("skill check");
    assert_eq!(snapshot.overall_state, "blocked");
    assert_eq!(skill.state, "blocked");
    assert_eq!(
        skill.reason_code,
        "readiness.skills.requested_skill_missing"
    );
    assert!(skill.evidence_json.contains("skill.missing"));
    Ok(())
}

#[tokio::test]
async fn readiness_reports_prompt_context_for_no_session_prompt_without_events() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;

    let snapshot = service
        .get_readiness(zen_agent_app::ReadinessRequest {
            prompt_text: Some("hello prompt readiness".to_owned()),
            ..zen_agent_app::ReadinessRequest::default()
        })
        .await?;

    let prompt = snapshot
        .checks
        .iter()
        .find(|check| check.check_id == "prompt.context")
        .expect("prompt context check");
    assert_eq!(prompt.category, "prompt");
    assert_eq!(prompt.state, "ready");
    assert_eq!(prompt.reason_code, "readiness.prompt_context.ok");
    assert!(prompt.evidence_json.contains("\"pressure_state\":\"OK\""));
    assert!(prompt.evidence_json.contains("\"replay_event_count\":0"));
    Ok(())
}

#[tokio::test]
async fn readiness_warns_when_prompt_context_pressure_is_warn() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let long_prompt = "w".repeat(23_000);

    let snapshot = service
        .get_readiness(zen_agent_app::ReadinessRequest {
            prompt_text: Some(long_prompt),
            ..zen_agent_app::ReadinessRequest::default()
        })
        .await?;

    let prompt = snapshot
        .checks
        .iter()
        .find(|check| check.check_id == "prompt.context")
        .expect("prompt context check");
    assert_eq!(prompt.state, "warning");
    assert_eq!(prompt.reason_code, "readiness.prompt_context.pressure_warn");
    assert!(prompt.evidence_json.contains("\"pressure_state\":\"WARN\""));
    Ok(())
}

#[tokio::test]
async fn readiness_blocks_when_prompt_context_pressure_is_critical_without_recovery() -> Result<()>
{
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let critical_prompt = "c".repeat(30_000);

    let snapshot = service
        .get_readiness(zen_agent_app::ReadinessRequest {
            prompt_text: Some(critical_prompt),
            ..zen_agent_app::ReadinessRequest::default()
        })
        .await?;

    let prompt = snapshot
        .checks
        .iter()
        .find(|check| check.check_id == "prompt.context")
        .expect("prompt context check");
    assert_eq!(snapshot.overall_state, "blocked");
    assert_eq!(prompt.state, "blocked");
    assert_eq!(
        prompt.reason_code,
        "readiness.prompt_context.pressure_critical"
    );
    Ok(())
}

#[test]
fn readiness_policy_check_blocks_missing_required_sandbox_capability() {
    let check = zen_agent_app::build_policy_sandbox_budget_readiness_check_for_test(
        zen_agent_app::PolicySandboxBudgetReadinessInput {
            session_id: Some("session-1".to_owned()),
            requested_tool_name: Some("native.fs.read".to_owned()),
            requested_tool_requires_approval: false,
            requested_tool_missing_sandbox_capabilities: vec!["workspace_read".to_owned()],
            approval_required_tool_names: vec![],
            consumed_tool_units: Some(0),
            max_tool_units: Some(16),
            estimated_tool_units: 1,
        },
    );

    assert_eq!(check.state, "blocked");
    assert_eq!(check.reason_code, "readiness.sandbox.missing_capability");
}

#[tokio::test]
async fn aggregated_diagnostics_reports_recurring_trigger_gate_and_next_due() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    service
        .autonomy()
        .set_workspace_autonomy_level("default", "DRAFT_ONLY")
        .await?;
    let goal = service
        .stewardship()
        .create_stewardship_goal(zen_agent_app::CreateStewardshipGoalRequest {
            title: "Recurring diagnostics".to_owned(),
            success_criteria: "show recurring trigger evidence".to_owned(),
            stewardship_scope: "schedule".to_owned(),
        })
        .await?;
    let intent = service
        .stewardship()
        .create_schedule_intent(zen_agent_app::CreateScheduleIntentRequest {
            workspace_id: "default".to_owned(),
            goal_id: Some(goal.goal_id.clone()),
            natural_language: "daily at 09:00 UTC draft report".to_owned(),
            target_channel_id: None,
            allowed_tools: vec![],
            required_autonomy_level: "DRAFT_ONLY".to_owned(),
        })
        .await?;
    service
        .stewardship()
        .approve_schedule_intent(&intent.schedule_intent_id, "operator approved".to_owned())
        .await?;
    let activated = service
        .stewardship()
        .activate_schedule_intent(zen_agent_app::ActivateScheduleIntentRequest {
            schedule_intent_id: intent.schedule_intent_id,
            operator_note: "activate recurring diagnostics".to_owned(),
        })
        .await?;

    let diagnostics = service
        .diagnostics()
        .inspect_aggregated_diagnostics(zen_agent_app::AggregatedDiagnosticsRequest {
            session_id: None,
            goal_id: Some(goal.goal_id),
            channel_adapter_id: None,
            limit: 20,
        })
        .await?;
    assert_eq!(diagnostics.recurring_trigger_count, 1);
    assert_eq!(
        diagnostics.latest_recurring_trigger_id.as_deref(),
        Some(activated.watch_trigger_id.as_str())
    );
    assert_eq!(
        diagnostics.latest_scheduler_gate_policy.as_deref(),
        Some("NORMAL")
    );
    assert!(diagnostics.latest_recurring_next_due_at.is_some());
    Ok(())
}

#[tokio::test]
async fn aggregated_diagnostics_reports_paused_scheduler_gate_degraded_section() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    service
        .autonomy()
        .set_workspace_autonomy_level("default", "DRAFT_ONLY")
        .await?;
    let goal = service
        .stewardship()
        .create_stewardship_goal(zen_agent_app::CreateStewardshipGoalRequest {
            title: "Paused recurring diagnostics".to_owned(),
            success_criteria: "show paused recurring trigger".to_owned(),
            stewardship_scope: "schedule".to_owned(),
        })
        .await?;
    let intent = service
        .stewardship()
        .create_schedule_intent(zen_agent_app::CreateScheduleIntentRequest {
            workspace_id: "default".to_owned(),
            goal_id: Some(goal.goal_id.clone()),
            natural_language: "daily at 09:00 UTC draft report".to_owned(),
            target_channel_id: None,
            allowed_tools: vec![],
            required_autonomy_level: "DRAFT_ONLY".to_owned(),
        })
        .await?;
    service
        .stewardship()
        .approve_schedule_intent(&intent.schedule_intent_id, "operator approved".to_owned())
        .await?;
    let activated = service
        .stewardship()
        .activate_schedule_intent(zen_agent_app::ActivateScheduleIntentRequest {
            schedule_intent_id: intent.schedule_intent_id,
            operator_note: "activate recurring diagnostics".to_owned(),
        })
        .await?;
    service
        .stewardship()
        .pause_recurring_trigger(zen_agent_app::PauseRecurringTriggerRequest {
            watch_trigger_id: activated.watch_trigger_id,
            reason: "operator pause".to_owned(),
        })
        .await?;

    let diagnostics = service
        .diagnostics()
        .inspect_aggregated_diagnostics(zen_agent_app::AggregatedDiagnosticsRequest {
            session_id: None,
            goal_id: Some(goal.goal_id),
            channel_adapter_id: None,
            limit: 20,
        })
        .await?;
    assert_eq!(
        diagnostics.latest_scheduler_gate_policy.as_deref(),
        Some("PAUSED")
    );
    assert_eq!(
        diagnostics.latest_scheduler_gate_reason.as_deref(),
        Some("USER_DISABLED")
    );
    assert!(diagnostics
        .recurring_trigger_degraded_reason
        .as_deref()
        .unwrap_or_default()
        .contains("paused"));
    assert!(diagnostics
        .degraded_sections
        .contains(&"recurring_triggers".to_owned()));
    Ok(())
}

#[tokio::test]
async fn readiness_projects_remote_registry_source_without_fetching_catalog() -> anyhow::Result<()>
{
    let workspace = unique_workspace("remote-registry-static-readiness")?;
    let database_url = temp_db_url("remote-registry-static-readiness");
    let service = build_test_app_with_database_url_workspace_root_and_chat_model(
        &database_url,
        workspace,
        StubChatModel,
    )
    .await?;

    let readiness = service
        .get_readiness(zen_agent_app::ReadinessRequest::default())
        .await?;

    assert_eq!(readiness.side_effects, "none");
    let registry = readiness
        .checks
        .iter()
        .find(|check| check.check_id == "registry.static_config")
        .expect("registry readiness");

    assert_eq!(registry.category, "diagnostics");
    assert_eq!(registry.reason_code, "readiness.registry.none_configured");
    assert!(registry.evidence_json.contains("\"side_effects\":\"none\""));
    assert!(!registry.evidence_json.contains("catalog_entries"));
    assert!(!registry.evidence_json.contains("sk-live-secret"));
    Ok(())
}

#[tokio::test]
async fn aggregated_diagnostics_reports_latest_scheduled_automation_run() -> Result<()> {
    let db_url = temp_db_url("scheduled-automation-run");
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(db_url.clone())
        .build_app()
        .await?;
    let (goal_id, trigger_id) = create_observe_only_scheduled_automation_goal(&service).await?;
    let due = force_recurring_trigger_due(&db_url, &trigger_id).await?;
    service
        .stewardship()
        .evaluate_follow_up_triggers(due + Duration::minutes(1), 10)
        .await?;
    let tick = service
        .stewardship()
        .execute_scheduled_automation_runs(zen_agent_app::ExecuteScheduledAutomationRunsRequest {
            workspace_id: "default".to_owned(),
            now: due + Duration::minutes(2),
            limit: 10,
        })
        .await?;
    assert_eq!(tick.observed_count, 1);

    let diagnostics = service
        .diagnostics()
        .inspect_aggregated_diagnostics(zen_agent_app::AggregatedDiagnosticsRequest {
            session_id: None,
            goal_id: Some(goal_id),
            channel_adapter_id: None,
            limit: 20,
        })
        .await?;

    assert_eq!(diagnostics.scheduled_automation_run_count, 1);
    assert_eq!(
        diagnostics.latest_scheduled_automation_state.as_deref(),
        Some("OBSERVED")
    );
    assert_eq!(
        diagnostics.latest_scheduled_automation_kind.as_deref(),
        Some("OBSERVE_ONLY")
    );
    assert_eq!(
        diagnostics
            .latest_scheduled_automation_autonomy_decision_kind
            .as_deref(),
        Some("OBSERVE_ONLY")
    );
    assert!(
        diagnostics
            .latest_scheduled_automation_run_id
            .as_deref()
            .unwrap_or_default()
            .len()
            > 8
    );
    assert!(diagnostics
        .scheduled_automation_degraded_reason
        .as_deref()
        .is_some_and(|reason| {
            reason.contains("schedule.run.missed") && reason.contains("action=RUN_LATEST")
        }));
    Ok(())
}

#[tokio::test]
async fn aggregated_diagnostics_reports_guard_compaction_learning_and_proactive_runtime_evidence(
) -> Result<()> {
    let db_url = temp_db_url("m8-proactive-diagnostics");
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(db_url.clone())
        .build_app()
        .await?;
    let session = service.session().start_session().await?;
    let goal = service
        .stewardship()
        .create_stewardship_goal(zen_agent_app::CreateStewardshipGoalRequest {
            title: "M8 proactive diagnostics".to_owned(),
            success_criteria: "Guard, compaction, learning, schedule, and automation are visible."
                .to_owned(),
            stewardship_scope: "release closure".to_owned(),
        })
        .await?;
    service
        .stewardship()
        .create_follow_up(zen_agent_app::CreateFollowUpRequest {
            goal_id: goal.goal_id.clone(),
            session_id: session.session_id.clone(),
            action_summary: "Collect proactive diagnostics evidence".to_owned(),
        })
        .await?;

    service.session().submit_prompt(
            session.session_id.clone(),
            "\nLEARNING_INTENT: kind=PROFILE_FACT_UPDATE; confidence=88; risk=LOW; dedupe=profile:m8.proactive; content=Prefer proactive diagnostics release evidence."
                .to_owned(),
        )
        .await?;
    service
        .session()
        .submit_prompt(
            session.session_id.clone(),
            "tool:native.echo {\"text\":\"m8 compaction evidence\"}".to_owned(),
        )
        .await?;

    service
        .autonomy()
        .set_workspace_autonomy_level("default", "OBSERVE_ONLY")
        .await?;
    let intent = service
        .stewardship()
        .create_schedule_intent(zen_agent_app::CreateScheduleIntentRequest {
            workspace_id: "default".to_owned(),
            goal_id: Some(goal.goal_id.clone()),
            natural_language: "daily at 09:00 UTC observe scheduled automation".to_owned(),
            target_channel_id: None,
            allowed_tools: vec![],
            required_autonomy_level: "OBSERVE_ONLY".to_owned(),
        })
        .await?;
    service
        .stewardship()
        .approve_schedule_intent(&intent.schedule_intent_id, "operator approved".to_owned())
        .await?
        .expect("approved schedule intent");
    let activated = service
        .stewardship()
        .activate_schedule_intent(zen_agent_app::ActivateScheduleIntentRequest {
            schedule_intent_id: intent.schedule_intent_id,
            operator_note: "activate m8 diagnostics".to_owned(),
        })
        .await?;
    let due = force_recurring_trigger_due(&db_url, &activated.watch_trigger_id).await?;
    service
        .stewardship()
        .evaluate_follow_up_triggers(due + Duration::minutes(1), 10)
        .await?;
    service
        .stewardship()
        .execute_scheduled_automation_runs(zen_agent_app::ExecuteScheduledAutomationRunsRequest {
            workspace_id: "default".to_owned(),
            now: due + Duration::minutes(2),
            limit: 10,
        })
        .await?;

    let diagnostics = service
        .diagnostics()
        .inspect_aggregated_diagnostics(zen_agent_app::AggregatedDiagnosticsRequest {
            session_id: Some(session.session_id),
            goal_id: None,
            channel_adapter_id: None,
            limit: 20,
        })
        .await?;

    assert!(diagnostics.learning_intent_count >= 1);
    assert!(diagnostics.pending_learning_intent_count >= 1);
    assert_eq!(
        diagnostics.latest_learning_intent_kind.as_deref(),
        Some("PROFILE_FACT_UPDATE")
    );
    assert_eq!(
        diagnostics.latest_prompt_guard_verdict.as_deref(),
        Some("ALLOW")
    );
    assert!(diagnostics.latest_tool_compaction_rule_id.is_some());
    assert!(
        diagnostics
            .latest_tool_compaction_original_bytes
            .unwrap_or_default()
            > 0
    );
    assert!(
        diagnostics
            .latest_tool_compaction_compacted_bytes
            .unwrap_or_default()
            > 0
    );
    assert!(diagnostics.memory_evidence_chunk_count >= 1);
    assert!(diagnostics.schedule_intent_count >= 1);
    assert!(diagnostics.recurring_trigger_count >= 1);
    assert_eq!(
        diagnostics.latest_scheduler_gate_policy.as_deref(),
        Some("NORMAL")
    );
    assert!(diagnostics.scheduled_automation_run_count >= 1);
    assert_eq!(
        diagnostics.latest_scheduled_automation_state.as_deref(),
        Some("OBSERVED")
    );
    Ok(())
}

#[tokio::test]
async fn aggregated_diagnostics_marks_scheduled_automation_blocked_or_degraded() -> Result<()> {
    let db_url = temp_db_url("scheduled-automation-blocked");
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(db_url.clone())
        .build_app()
        .await?;
    let (goal_id, trigger_id) = create_observe_only_scheduled_automation_goal(&service).await?;
    let due = force_recurring_trigger_due(&db_url, &trigger_id).await?;
    service
        .stewardship()
        .evaluate_follow_up_triggers(due + Duration::minutes(1), 10)
        .await?;
    service
        .stewardship()
        .pause_recurring_trigger(zen_agent_app::PauseRecurringTriggerRequest {
            watch_trigger_id: trigger_id,
            reason: "operator paused before automation".to_owned(),
        })
        .await?
        .expect("paused trigger");

    service
        .stewardship()
        .execute_scheduled_automation_runs(zen_agent_app::ExecuteScheduledAutomationRunsRequest {
            workspace_id: "default".to_owned(),
            now: due + Duration::minutes(2),
            limit: 10,
        })
        .await?;

    let diagnostics = service
        .diagnostics()
        .inspect_aggregated_diagnostics(zen_agent_app::AggregatedDiagnosticsRequest {
            session_id: None,
            goal_id: Some(goal_id),
            channel_adapter_id: None,
            limit: 20,
        })
        .await?;

    assert_eq!(diagnostics.scheduled_automation_run_count, 1);
    assert_eq!(
        diagnostics.latest_scheduled_automation_state.as_deref(),
        Some("BLOCKED")
    );
    assert!(diagnostics
        .scheduled_automation_degraded_reason
        .as_deref()
        .unwrap_or_default()
        .contains("scheduler gate"));
    assert!(diagnostics
        .degraded_sections
        .contains(&"scheduled_automation".to_owned()));
    Ok(())
}

#[tokio::test]
async fn aggregated_diagnostics_reports_schedule_intent_counts_and_latest_due() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let goal = service
        .stewardship()
        .create_stewardship_goal(zen_agent_app::CreateStewardshipGoalRequest {
            title: "Schedule diagnostics".to_owned(),
            success_criteria: "show schedule intent evidence".to_owned(),
            stewardship_scope: "schedule".to_owned(),
        })
        .await?;
    service
        .stewardship()
        .create_schedule_intent(zen_agent_app::CreateScheduleIntentRequest {
            workspace_id: "default".to_owned(),
            goal_id: Some(goal.goal_id.clone()),
            natural_language: "daily at 09:00 UTC draft report".to_owned(),
            target_channel_id: None,
            allowed_tools: vec![],
            required_autonomy_level: "OBSERVE_ONLY".to_owned(),
        })
        .await?;

    let diagnostics = service
        .diagnostics()
        .inspect_aggregated_diagnostics(zen_agent_app::AggregatedDiagnosticsRequest {
            session_id: None,
            goal_id: Some(goal.goal_id),
            channel_adapter_id: None,
            limit: 20,
        })
        .await?;
    assert_eq!(diagnostics.schedule_intent_count, 1);
    assert_eq!(diagnostics.pending_schedule_intent_count, 1);
    assert_eq!(
        diagnostics.latest_schedule_intent_state.as_deref(),
        Some("PENDING_REVIEW")
    );
    assert!(diagnostics.latest_schedule_next_due_at.is_some());
    assert_eq!(diagnostics.schedule_intent_degraded_reason, None);
    Ok(())
}

#[tokio::test]
async fn aggregated_diagnostics_by_session_reports_goal_channel_autonomy_and_delivery() -> Result<()>
{
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    service.channel().ensure_builtin_channel_seeds().await?;
    service
        .channel()
        .enable_channel_by_adapter_id("email.default")
        .await?;
    service
        .autonomy()
        .set_workspace_autonomy_level("default", "DRAFT_ONLY")
        .await?;
    let session = service.session().start_session().await?;
    let goal = service
        .stewardship()
        .create_stewardship_goal(zen_agent_app::CreateStewardshipGoalRequest {
            title: "Aggregated diagnostics".to_owned(),
            success_criteria: "Aggregate session, goal, channel, autonomy and draft evidence."
                .to_owned(),
            stewardship_scope: "diagnostics".to_owned(),
        })
        .await?;
    let follow_up = service
        .stewardship()
        .create_follow_up(zen_agent_app::CreateFollowUpRequest {
            goal_id: goal.goal_id.clone(),
            session_id: session.session_id.clone(),
            action_summary: "Draft diagnostics reply".to_owned(),
        })
        .await?;
    service
        .channel()
        .approve_channel_binding(zen_agent_app::ChannelBindingReviewRequest {
            adapter_id: "email.default".to_owned(),
            external_user_id: "pilot@example.com".to_owned(),
            external_thread_id: "subject:v0.5.2-pilot".to_owned(),
            workspace_id: "default".to_owned(),
            session_id: Some(session.session_id.clone()),
            reason: "approve diagnostics sender".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;
    service
        .channel()
        .submit_channel_ingress(zen_agent_app::ChannelIngressRequest {
            adapter_id: "email.default".to_owned(),
            external_message_id: "agg-session-msg".to_owned(),
            external_thread_id: "subject:v0.5.2-pilot".to_owned(),
            external_user_id: "pilot@example.com".to_owned(),
            text: "external message for aggregated diagnostics".to_owned(),
            attachments_json: "[]".to_owned(),
            cursor: None,
            received_at: None,
            skill_names: vec![],
        })
        .await?;
    service
        .stewardship()
        .manual_resume_follow_up(&follow_up.follow_up_task_id, "ready".to_owned())
        .await?;
    service
        .stewardship()
        .draft_resume_follow_up(zen_agent_app::DraftFollowUpResumeRequest {
            follow_up_task_id: follow_up.follow_up_task_id,
            operator_reason: "diagnostics draft".to_owned(),
        })
        .await?;

    let snapshot = service
        .diagnostics()
        .inspect_aggregated_diagnostics(zen_agent_app::AggregatedDiagnosticsRequest {
            session_id: Some(session.session_id.clone()),
            goal_id: None,
            channel_adapter_id: None,
            limit: 20,
        })
        .await?;

    assert_eq!(snapshot.scope_kind, "SESSION");
    assert_eq!(
        snapshot.session_id.as_deref(),
        Some(session.session_id.as_str())
    );
    assert_eq!(
        snapshot.active_goal_id.as_deref(),
        Some(goal.goal_id.as_str())
    );
    assert!(snapshot.goal_memory_link_count >= 3);
    assert_eq!(
        snapshot.latest_draft_status.as_deref(),
        Some("DRAFT_CREATED")
    );
    assert!(snapshot.latest_autonomy_decision_kind.is_some());
    assert!(snapshot.latest_channel_adapter_id.is_some());
    Ok(())
}

#[tokio::test]
async fn aggregated_diagnostics_by_goal_reports_evidence_graph() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let session = service.session().start_session().await?;
    let goal = service
        .stewardship()
        .create_stewardship_goal(zen_agent_app::CreateStewardshipGoalRequest {
            title: "Goal diagnostics".to_owned(),
            success_criteria: "Goal evidence graph is visible.".to_owned(),
            stewardship_scope: "goal diagnostics".to_owned(),
        })
        .await?;
    service
        .stewardship()
        .create_follow_up(zen_agent_app::CreateFollowUpRequest {
            goal_id: goal.goal_id.clone(),
            session_id: session.session_id.clone(),
            action_summary: "Collect goal evidence".to_owned(),
        })
        .await?;
    service
        .session()
        .submit_prompt(session.session_id, "hello goal diagnostics".to_owned())
        .await?;

    let snapshot = service
        .diagnostics()
        .inspect_aggregated_diagnostics(zen_agent_app::AggregatedDiagnosticsRequest {
            session_id: None,
            goal_id: Some(goal.goal_id.clone()),
            channel_adapter_id: None,
            limit: 20,
        })
        .await?;

    assert_eq!(snapshot.scope_kind, "GOAL");
    assert_eq!(snapshot.goal_id.as_deref(), Some(goal.goal_id.as_str()));
    assert!(snapshot
        .goal_memory_links
        .iter()
        .any(|link| link.kind == "TASK"));
    assert!(snapshot.follow_up_count >= 1);
    assert_eq!(snapshot.watch_trigger_count, 0);
    Ok(())
}

#[tokio::test]
async fn diagnostics_include_memory_evidence_counts_and_latest_source_state() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "use a tool to echo hello".to_owned(),
        )
        .await?;

    let session_snapshot = service
        .session()
        .inspect_session(started.session_id.clone(), 0, 16)
        .await?;
    assert!(
        session_snapshot
            .memory_evidence_chunk_count
            .unwrap_or_default()
            >= 1
    );
    assert_eq!(
        session_snapshot.memory_evidence_pending_review_count,
        Some(0)
    );
    assert_eq!(
        session_snapshot
            .latest_memory_evidence_source_kind
            .as_deref(),
        Some("TOOL_OUTPUT_PROJECTION")
    );
    assert_eq!(
        session_snapshot
            .latest_memory_evidence_lifecycle_state
            .as_deref(),
        Some("ADMITTED")
    );
    assert!(session_snapshot
        .latest_memory_evidence_chunk_id
        .as_deref()
        .unwrap_or_default()
        .starts_with("mev:"));
    assert_eq!(
        session_snapshot.memory_evidence_source_ordering.as_deref(),
        Some("SESSION")
    );
    assert!(
        session_snapshot
            .memory_evidence_prompt_summary_count
            .unwrap_or_default()
            >= 1
    );

    let aggregated = service
        .diagnostics()
        .inspect_aggregated_diagnostics(zen_agent_app::AggregatedDiagnosticsRequest {
            session_id: Some(started.session_id),
            goal_id: None,
            channel_adapter_id: None,
            limit: 20,
        })
        .await?;
    assert!(aggregated.memory_evidence_chunk_count >= 1);
    assert_eq!(aggregated.memory_evidence_pending_review_count, 0);
    assert_eq!(
        aggregated.latest_memory_evidence_source_kind.as_deref(),
        Some("TOOL_OUTPUT_PROJECTION")
    );
    assert_eq!(
        aggregated.latest_memory_evidence_lifecycle_state.as_deref(),
        Some("ADMITTED")
    );
    assert!(aggregated
        .latest_memory_evidence_chunk_id
        .as_deref()
        .unwrap_or_default()
        .starts_with("mev:"));
    assert_eq!(aggregated.memory_evidence_degraded_reason, None);
    Ok(())
}

#[tokio::test]
async fn inspect_session_surfaces_budget_and_recent_runtime_events() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    let submitted = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.echo {\"text\":\"hello diagnostics\"}".to_owned(),
        )
        .await?;

    let snapshot = service
        .session()
        .inspect_session(started.session_id.clone(), 1, 8)
        .await?;

    assert_eq!(snapshot.session.session_id, started.session_id);
    assert_eq!(
        snapshot.latest_task.as_ref().expect("latest task").task_id,
        submitted.task_id
    );
    assert!(snapshot.budget_usage.consumed_tool_units >= 1);
    assert!(snapshot
        .runtime_events
        .iter()
        .any(|event| event.event_kind == "ToolCallCompleted"));
    Ok(())
}

#[tokio::test]
async fn inspect_task_surfaces_latest_approval_and_task_events() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    let waiting = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:legacy.echo hello".to_owned(),
        )
        .await?;

    let snapshot = service
        .task()
        .inspect_task(waiting.task_id.clone(), 0, 8)
        .await?;

    assert_eq!(snapshot.task.task_id, waiting.task_id);
    assert_eq!(
        snapshot
            .latest_approval
            .as_ref()
            .map(|approval| approval.approval_state.as_str()),
        Some("PENDING")
    );
    assert!(snapshot.tool_calls.is_empty());
    assert!(snapshot
        .task_events
        .iter()
        .any(|event| event.event_kind == "TaskTransitioned"));
    Ok(())
}

#[tokio::test]
async fn inspect_task_surfaces_completed_tool_calls() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    let completed = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.echo {\"text\":\"hello diagnostics\"}".to_owned(),
        )
        .await?;

    let snapshot = service
        .task()
        .inspect_task(completed.task_id.clone(), 0, 8)
        .await?;

    assert_eq!(snapshot.task.task_id, completed.task_id);
    assert!(snapshot
        .tool_calls
        .iter()
        .any(|call| call.tool_name == "native.echo"));
    assert!(snapshot
        .background_jobs
        .iter()
        .any(|job| job.job_type == "memory_evidence.summary"));
    Ok(())
}

#[tokio::test]
async fn diagnostics_keep_approval_state_but_omit_actions_and_notes() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    let waiting = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "approval:deploy prod".to_owned(),
        )
        .await?;

    let id = waiting.approval_request_id.expect("approval id");
    service
        .task()
        .respond_approval(id.clone(), "deny".to_owned(), "not safe".to_owned())
        .await?;

    let original = service
        .task()
        .get_approval_request(id)
        .await?
        .expect("original approval");
    assert_eq!(original.resolution_note.as_deref(), Some("not safe"));
    assert!(original.requested_action.contains("deploy prod"));
    let task = service.task().inspect_task(waiting.task_id, 0, 12).await?;
    let snapshot = service
        .session()
        .inspect_session(started.session_id, 0, 12)
        .await?;

    let rendered = format!("{snapshot:?} {task:?}");
    assert!(!rendered.contains("deploy prod"));
    assert!(!rendered.contains("not safe"));
    let approval = snapshot.latest_approval.expect("latest approval");
    assert_eq!(approval.approval_state, "DENIED");
    assert!(approval.resolution_note.is_none());
    assert_eq!(
        snapshot.latest_task.expect("latest task").lifecycle_state,
        "CANCELED"
    );
    Ok(())
}

#[tokio::test]
async fn diagnostics_surface_failed_model_tool_loop_reason() -> Result<()> {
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
        .expect_err("failing tool should fail");

    assert!(err.to_string().contains("missing field"));
    let session = service
        .session()
        .get_session(started.session_id.clone())
        .await?
        .expect("session should exist");
    let task_id = session.latest_task_id.expect("task id");
    let snapshot = service.task().inspect_task(task_id, 0, 12).await?;

    assert_eq!(snapshot.task.lifecycle_state, "FAILED");
    assert!(snapshot
        .tool_calls
        .iter()
        .any(|call| call.lifecycle_state == "FAILED"));
    assert!(snapshot.task_events.iter().any(|event| {
        event.event_kind == "TaskTransitioned"
            && event.payload_json.contains("tool execution failed")
    }));
    Ok(())
}

#[tokio::test]
async fn task_diagnostics_explain_waiting_approval_as_stuck_reason() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    let waiting = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:legacy.echo hello".to_owned(),
        )
        .await?;

    let snapshot = service.task().inspect_task(waiting.task_id, 0, 8).await?;

    assert_eq!(
        snapshot.latest_stuck_reason.as_deref(),
        Some("latest_stuck_reason: waiting_approval approval_state=PENDING")
    );
    assert_eq!(snapshot.latest_failure_chain, None);
    Ok(())
}

#[tokio::test]
async fn inspect_session_reports_latest_streaming_cursor_and_event_type() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    service
        .session()
        .submit_prompt(started.session_id.clone(), "hello diagnostics".to_owned())
        .await?;

    let snapshot = service
        .session()
        .inspect_session(started.session_id, 0, 20)
        .await?;

    assert!(snapshot.latest_runtime_sequence_no >= 1);
    assert_eq!(
        snapshot.latest_streaming_event_type.as_deref(),
        Some("TaskStateChanged")
    );
    assert!(snapshot
        .runtime_events
        .iter()
        .any(|event| event.event_kind == "AssistantDelta"));
    Ok(())
}

#[tokio::test]
async fn memory_recall_diagnostics_omit_private_titles_and_query_terms() -> Result<()> {
    use sqlx::Connection;

    let url = temp_db_url("private-recall");
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&url)
        .build_memory_aware()
        .await?;
    let sid = app.session().start_session().await?.session_id;
    let title = "PrivateTitleFixture";
    let query = "zenprivatemarker";
    let body = format!("PrivateBodyFixture {query}");
    let memory = app
        .memory()
        .remember_user_memory(title.into(), body.clone())
        .await?;
    let messages = app
        .submit_prompt_and_capture_messages(sid.clone(), query.into())
        .await?;
    assert!(zen_agent_app::combined_system_message_content(&messages).contains(&body));
    assert!(messages
        .last()
        .is_some_and(|message| message.content == query));

    let mut db = sqlx::SqliteConnection::connect(&url).await?;
    let latest = "SELECT sequence_no, payload_json FROM runtime_events
                  WHERE session_id=? AND event_kind='ContextSignalEmitted'
                  ORDER BY sequence_no DESC LIMIT 1";
    let (seq, raw): (i64, String) = sqlx::query_as(latest).bind(&sid).fetch_one(&mut db).await?;
    let mut signal: ContextSignalEmittedPayload = serde_json::from_str(&raw)?;
    assert_eq!(signal.memory_recall_citations.len(), 1);
    let citation = &mut signal.memory_recall_citations[0];
    assert_eq!(citation.memory_id, memory.memory_id);
    assert_eq!(citation.scope, "USER");
    assert!(citation.score > 0);
    let score = citation.score;
    let is_private = |text: &str| {
        [query, title, "PrivateBodyFixture", "terms="]
            .iter()
            .any(|marker| text.contains(marker))
    };
    assert!(!is_private(&raw), "new context event retained recall text");
    let view = app.session().inspect_session(sid.clone(), 0, 64).await?;
    assert!(!is_private(&format!("{view:?}")));

    // Recreate both legacy encodings in the fixture. Inspection must only
    // redact the returned page and aggregate, never rewrite the journal.
    citation.title = title.into();
    citation.matched_terms = vec![query.into()];
    let summary = format!("results=1,scope=USER,score={score},terms={query}|other");
    signal.note = format!(
        "memory_recall=ok memory_recall_count=1 memory_recall_summary={summary} profile_context=ok"
    );
    for structured in [false, true] {
        signal.memory_recall_summary = structured.then(|| summary.clone());
        let original = serde_json::to_string(&signal)?;
        sqlx::query(
            "UPDATE runtime_events SET payload_json=? WHERE session_id=? AND sequence_no=?",
        )
        .bind(&original)
        .bind(&sid)
        .bind(seq)
        .execute(&mut db)
        .await?;
        let view = app
            .session()
            .inspect_session(sid.clone(), seq - 1, 1)
            .await?;
        assert_eq!(view.runtime_events[0].sequence_no, seq);
        assert!(
            !is_private(&format!("{view:?}")),
            "legacy recall text in diagnostics"
        );
        assert_eq!(view.memory_recall_count, Some(1));
        assert_eq!(view.memory_recall_citations[0].memory_id, memory.memory_id);
        assert_eq!(view.memory_recall_citations[0].score, score);
        assert!(view
            .latest_memory_recall_summary
            .as_deref()
            .unwrap()
            .contains("scope=USER"));
        let page: ContextSignalEmittedPayload =
            serde_json::from_str(&view.runtime_events[0].payload_json)?;
        assert_eq!(page.memory_recall_citations, view.memory_recall_citations);
        assert!(page.note.contains("profile_context=ok"));
        let (_, stored): (i64, String) =
            sqlx::query_as(latest).bind(&sid).fetch_one(&mut db).await?;
        assert!(stored == original, "inspection changed the original event");
    }

    app.memory()
        .attempt_session_memory_write_for_test(
            sid.clone(),
            signal.task_id,
            "post-turn".into(),
            "note".into(),
        )
        .await?;
    let (next, copied): (i64, String) =
        sqlx::query_as(latest).bind(&sid).fetch_one(&mut db).await?;
    assert!(next > seq && copied.contains("memory_write=ok"));
    assert!(
        !is_private(&copied),
        "memory write copied private recall text"
    );
    Ok(())
}

#[tokio::test]
async fn memory_write_failure_is_visible_in_diagnostics_without_blocking_turn() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_write_failing()
        .await?;
    let started = service.session().start_session().await?;

    let submitted = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "remember this after final answer".to_owned(),
        )
        .await?;
    service
        .memory()
        .attempt_session_memory_write_for_test(
            started.session_id.clone(),
            submitted.task_id.clone(),
            "post-turn".to_owned(),
            "remember this after final answer".to_owned(),
        )
        .await?;

    assert_eq!(submitted.task_lifecycle_state, "COMPLETED");
    let diagnostics = service
        .session()
        .inspect_session(started.session_id, 0, 20)
        .await?;
    assert_eq!(diagnostics.memory_write_state.as_deref(), Some("DEGRADED"));
    assert!(diagnostics.runtime_events.iter().any(|event| {
        event.event_kind == "ContextSignalEmitted"
            && event.payload_json.contains("memory_write=degraded")
            && event.payload_json.contains("memory_write_error=unknown")
            && event
                .payload_json
                .contains("memory_write_note=write_failed_non_terminal")
    }));
    Ok(())
}

#[tokio::test]
async fn memory_write_success_is_visible_in_diagnostics() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    let submitted = service
        .session()
        .submit_prompt(started.session_id.clone(), "remember success".to_owned())
        .await?;
    service
        .memory()
        .attempt_session_memory_write_for_test(
            started.session_id.clone(),
            submitted.task_id,
            "post-turn".to_owned(),
            "remember success".to_owned(),
        )
        .await?;

    let diagnostics = service
        .session()
        .inspect_session(started.session_id, 0, 24)
        .await?;
    assert_eq!(diagnostics.memory_write_state.as_deref(), Some("OK"));
    assert!(diagnostics.runtime_events.iter().any(|event| {
        event.event_kind == "ContextSignalEmitted"
            && event.payload_json.contains("memory_write=ok")
            && event.payload_json.contains("memory_write_note=written")
    }));
    Ok(())
}

#[tokio::test]
async fn inspect_session_reports_m3_context_memory_compression_recovery_state() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_frontier_release_default(FrontierRuntimeMode::Legacy)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    service
        .memory()
        .remember_user_memory(
            "preference".to_owned(),
            "Prefer explicit recovery notes.".to_owned(),
        )
        .await?;
    for turn in 0..6 {
        service
            .session()
            .submit_prompt(
                started.session_id.clone(),
                format!("turn-{turn}: use explicit recovery notes"),
            )
            .await?;
    }

    let snapshot = service
        .session()
        .inspect_session(started.session_id, 0, 32)
        .await?;

    assert_eq!(
        snapshot.latest_context_pressure_state.as_deref(),
        Some("OK")
    );
    assert!(snapshot.latest_context_used_units.unwrap_or_default() > 0);
    assert_eq!(snapshot.memory_recall_state.as_deref(), Some("OK"));
    assert!(snapshot.memory_recall_count.unwrap_or_default() >= 1);
    assert_eq!(
        snapshot.recovery_projection_state.as_deref(),
        Some("PERSISTED")
    );
    assert!(snapshot
        .latest_compression_summary
        .as_deref()
        .unwrap_or("")
        .contains("threshold_exceeded"));
    assert_eq!(
        snapshot.latest_recovery_path.as_deref(),
        Some("latest_recovery_path: projection=PERSISTED memory_recall=OK")
    );
    Ok(())
}

#[tokio::test]
async fn compaction_checkpoint_diagnostics_projects_latest_checkpoint_summary() -> Result<()> {
    let db_url = temp_db_url("compaction-checkpoint-diagnostics");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let now = OffsetDateTime::now_utc();
    let session = SessionRecord {
        owner_id: zen_agent_domain::UserId::local_single_user(),
        project_id: None,
        repository_binding_id: None,
        repository_binding_version: None,
        base_sha: None,
        head_branch: None,
        session_id: SessionId(Uuid::new_v4()),
        workspace_id: "default".to_owned(),
        authorization_root: std::env::temp_dir(),
        working_directory: std::env::temp_dir(),
        lifecycle_state: SessionLifecycleState::Idle,
        created_at: now,
        updated_at: now,
    };
    store.create_session(session.clone()).await?;
    let checkpoint = CompactionCheckpointRecord::new(
        session.session_id.clone(),
        CompressionLayer::Microcompact,
        "threshold_warn",
        1,
        3,
        4096,
        1024,
        1200,
        320,
        "retain_decisions",
        "drop_repeated_tool_noise",
        None,
        None,
    )?;
    let checkpoint_id = checkpoint.evidence.checkpoint_id.0.to_string();

    store.insert_compaction_checkpoint(checkpoint).await?;

    let diagnostics = zen_agent_app::build_latest_compaction_checkpoint_diagnostics_for_test(
        &store,
        &session.session_id,
        Some(9),
    )
    .await?;

    assert_eq!(
        diagnostics.checkpoint_id.as_deref(),
        Some(checkpoint_id.as_str())
    );
    assert_eq!(diagnostics.layer.as_deref(), Some("microcompact"));
    assert_eq!(
        diagnostics.trigger_reason.as_deref(),
        Some("threshold_warn")
    );
    assert_eq!(diagnostics.source_sequence_start, Some(1));
    assert_eq!(diagnostics.source_sequence_end, Some(3));
    assert_eq!(diagnostics.checkpoint_gap, Some(6));
    assert!(diagnostics.microcompact_available);
    Ok(())
}

#[tokio::test]
async fn llm_compaction_diagnostics_projects_default_disabled_and_latest_fallback() -> Result<()> {
    let db_url = temp_db_url("llm-compaction-diagnostics-builder");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = SessionRecord {
        owner_id: zen_agent_domain::UserId::local_single_user(),
        project_id: None,
        repository_binding_id: None,
        repository_binding_version: None,
        base_sha: None,
        head_branch: None,
        session_id: SessionId(Uuid::new_v4()),
        workspace_id: "default".to_owned(),
        authorization_root: std::env::temp_dir(),
        working_directory: std::env::temp_dir(),
        lifecycle_state: SessionLifecycleState::Idle,
        created_at: OffsetDateTime::now_utc(),
        updated_at: OffsetDateTime::now_utc(),
    };
    store.create_session(session.clone()).await?;

    let disabled = zen_agent_app::build_llm_compaction_diagnostics_for_test(
        &store,
        &session.session_id,
        &LlmCompactionPolicy::default(),
    )
    .await?;
    assert!(!disabled.policy_enabled);
    assert_eq!(disabled.active_mode, "deterministic");
    assert_eq!(disabled.breaker_state, "operator_disabled");
    assert!(disabled.deterministic_fallback_available);

    let now = OffsetDateTime::now_utc();
    let attempt = LlmCompactionAttemptRecord::new(
        session.session_id.clone(),
        CompressionLayer::Microcompact,
        LlmCompactionMode::Fallback,
        Some("stub".to_owned()),
        Some("stub-model".to_owned()),
        1000,
        100,
        LlmCompactionAttemptState::FellBack,
        Some("unsafe_output".to_owned()),
        Some(zen_agent_domain::LlmCompactionValidationFailure::UnsafeSecretLikeOutput),
        Some(LlmCompactionBreakerReason::UnsafeOutput),
        Some(77),
        None,
    )?;
    let mut breaker = LlmCompactionBreakerRecord::new(session.session_id.clone(), true, now);
    breaker.state = LlmCompactionBreakerState::Open;
    breaker.reason = Some(LlmCompactionBreakerReason::UnsafeOutput);
    breaker.consecutive_failures = 1;
    breaker.opened_at = Some(now);
    breaker.latest_attempt_id = Some(attempt.attempt_id.clone());
    store.insert_llm_compaction_attempt(attempt.clone()).await?;
    store.upsert_llm_compaction_breaker(breaker).await?;

    let mut enabled = LlmCompactionPolicy::default();
    enabled.enabled = true;
    enabled.mode = LlmCompactionMode::LlmAssisted;
    let diagnostics = zen_agent_app::build_llm_compaction_diagnostics_for_test(
        &store,
        &session.session_id,
        &enabled,
    )
    .await?;
    assert_eq!(diagnostics.active_mode, "fallback");
    assert_eq!(diagnostics.breaker_state, "open");
    assert_eq!(diagnostics.breaker_reason.as_deref(), Some("unsafe_output"));
    assert_eq!(
        diagnostics.latest_attempt_id,
        Some(attempt.attempt_id.0.to_string())
    );
    assert_eq!(diagnostics.latest_attempt_provider.as_deref(), Some("stub"));
    assert_eq!(diagnostics.latest_attempt_cost_micros, Some(77));
    let rendered = format!("{diagnostics:?}").to_ascii_lowercase();
    assert!(!rendered.contains("raw provider response"));
    assert!(!rendered.contains("raw transcript"));
    assert!(!rendered.contains("api_key="));
    Ok(())
}

#[tokio::test]
async fn session_diagnostics_projects_persisted_llm_compaction_evidence() -> Result<()> {
    let db_url = temp_db_url("llm-compaction-session-diagnostics");
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(db_url.clone())
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    let session_id = SessionId(Uuid::parse_str(&started.session_id)?);
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let now = OffsetDateTime::now_utc();
    let attempt = LlmCompactionAttemptRecord::new(
        session_id.clone(),
        CompressionLayer::ReactiveRetryCompaction,
        LlmCompactionMode::Fallback,
        Some("stub".to_owned()),
        Some("stub-model".to_owned()),
        800,
        80,
        LlmCompactionAttemptState::FellBack,
        Some("provider_timeout".to_owned()),
        None,
        Some(LlmCompactionBreakerReason::ProviderTimeout),
        None,
        None,
    )?;
    let mut breaker = LlmCompactionBreakerRecord::new(session_id.clone(), true, now);
    breaker.state = LlmCompactionBreakerState::Open;
    breaker.reason = Some(LlmCompactionBreakerReason::ProviderTimeout);
    breaker.consecutive_failures = 3;
    breaker.opened_at = Some(now);
    breaker.latest_attempt_id = Some(attempt.attempt_id.clone());
    store.insert_llm_compaction_attempt(attempt).await?;
    store.upsert_llm_compaction_breaker(breaker).await?;

    let snapshot = service
        .session()
        .inspect_session(started.session_id, 0, 16)
        .await?;
    assert_eq!(snapshot.llm_compaction_policy_enabled, Some(false));
    assert_eq!(
        snapshot.llm_compaction_breaker_state.as_deref(),
        Some("open")
    );
    assert_eq!(
        snapshot.latest_llm_compaction_attempt_state.as_deref(),
        Some("fell_back")
    );
    assert_eq!(
        snapshot.latest_llm_compaction_fallback_reason.as_deref(),
        Some("provider_timeout")
    );
    assert_eq!(
        snapshot.llm_compaction_deterministic_fallback_available,
        Some(true)
    );
    Ok(())
}

#[tokio::test]
async fn session_diagnostics_projects_latest_tool_outcome_contract() -> Result<()> {
    let workspace = unique_workspace("diagnostics-tool-outcome")?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace)
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let waiting = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.fs.write {\"path\":\"missing/note.txt\",\"content\":\"blocked\"}"
                .to_owned(),
        )
        .await?;
    let _ = service
        .task()
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "approve".to_owned(),
            "ok".to_owned(),
        )
        .await
        .expect_err("post-approval execution should fail");

    let diagnostics = service
        .session()
        .inspect_session(started.session_id, 0, 64)
        .await?;

    assert_eq!(
        diagnostics.latest_tool_name.as_deref(),
        Some("native.fs.write")
    );
    assert_eq!(diagnostics.latest_tool_outcome.as_deref(), Some("FAILED"));
    assert_eq!(
        diagnostics.latest_tool_contract_kind.as_deref(),
        Some("tool_failed")
    );
    assert_eq!(diagnostics.latest_tool_not_executed, Some(false));
    assert!(diagnostics
        .latest_tool_message
        .as_deref()
        .unwrap_or_default()
        .contains("tool execution failed"));
    assert_eq!(
        diagnostics.latest_failure_chain.as_deref(),
        Some(
            "latest_failure_chain: latest tool: native.fs.write outcome=FAILED contract=tool_failed"
        )
    );

    Ok(())
}

#[tokio::test]
async fn tool_diagnostics_preserve_latest_outcome_and_compaction_evidence() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.echo {\"text\":\"diagnostics\"}".to_owned(),
        )
        .await?;

    let diagnostics = service
        .session()
        .inspect_session(started.session_id, 0, 64)
        .await?;

    assert_eq!(diagnostics.latest_tool_name.as_deref(), Some("native.echo"));
    assert!(diagnostics.latest_tool_outcome.is_some());
    assert!(diagnostics.tool_diagnostics.is_some());
    Ok(())
}

#[tokio::test]
async fn reopened_session_preserves_failed_tool_diagnostics_and_transcript() -> Result<()> {
    let db_url = temp_db_url("m4-reopen-failed-tool");
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(db_url.clone())
        .build_app()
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
    drop(service);

    let reopened = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(db_url.clone())
        .build_app()
        .await?;
    let diagnostics = reopened
        .session()
        .inspect_session(started.session_id.clone(), 0, 64)
        .await?;
    let transcript = reopened
        .session()
        .get_session_transcript(started.session_id.clone())
        .await?;

    assert_eq!(diagnostics.latest_tool_outcome.as_deref(), Some("FAILED"));
    assert_eq!(
        diagnostics.latest_tool_contract_kind.as_deref(),
        Some("tool_failed")
    );
    assert_eq!(diagnostics.latest_tool_not_executed, Some(false));
    assert!(diagnostics
        .latest_failure_chain
        .as_deref()
        .unwrap_or_default()
        .contains("contract=tool_failed"));
    assert!(transcript.items.iter().any(|item| {
        item.role.as_str() == "tool"
            && item.text.contains("tool_failed")
            && item.text.contains("not_executed")
    }));

    Ok(())
}

#[derive(Debug, Clone)]
struct MetadataTestModel {
    provider: String,
    model: String,
    supports_tools: bool,
    streaming_state: String,
    streaming_unsupported_reason: Option<String>,
    tool_calls_state: String,
    tool_calls_unsupported_reason: Option<String>,
    max_context_units: Option<u32>,
    calls: Arc<AtomicUsize>,
}

#[derive(Debug, Clone)]
struct ProviderUsageStreamingModel;

#[derive(Debug, Clone)]
struct HighProviderUsageStreamingModel;

#[derive(Debug, Clone)]
enum FailureMode {
    NormalizedTimeout,
    Unknown,
}

#[derive(Debug, Clone)]
struct PromptTooLongThenSuccessModel {
    calls: Arc<AtomicUsize>,
    fail_on_call: usize,
}

#[derive(Debug, Clone)]
struct BlockedFinalGuardModel {
    calls: Arc<AtomicUsize>,
}

impl PromptTooLongThenSuccessModel {
    fn new(fail_on_call: usize) -> Self {
        Self {
            calls: Arc::new(AtomicUsize::new(0)),
            fail_on_call,
        }
    }

    fn call_count(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

#[derive(Debug, Clone)]
struct FailingMetadataTestModel {
    provider: String,
    model: String,
    failure_mode: FailureMode,
}

#[async_trait]
impl ChatModelPort for PromptTooLongThenSuccessModel {
    async fn complete(
        &self,
        _request: ChatCompletionRequest,
    ) -> anyhow::Result<ChatCompletionResult> {
        let call_no = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
        if call_no == self.fail_on_call {
            return Err(zen_agent_domain::NormalizedProviderError::prompt_too_long(
                "maximum context length exceeded",
            )
            .into());
        }
        Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant("retry-ok"),
            },
        })
    }

    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        ChatModelCapabilityMetadata {
            provider: "test-provider".to_owned(),
            model: "retry-model".to_owned(),
            streaming_state: "supported".to_owned(),
            streaming_unsupported_reason: None,
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
            max_context_units: Some(8_000),
        }
    }
}

#[async_trait]
impl ChatModelPort for BlockedFinalGuardModel {
    async fn complete(
        &self,
        _request: ChatCompletionRequest,
    ) -> anyhow::Result<ChatCompletionResult> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant("must not be called"),
            },
        })
    }

    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        ChatModelCapabilityMetadata {
            provider: "blocked-final-guard".to_owned(),
            model: "blocked-final-guard".to_owned(),
            streaming_state: "supported".to_owned(),
            streaming_unsupported_reason: None,
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
            max_context_units: Some(1),
        }
    }
}

#[async_trait]
impl ChatModelPort for FailingMetadataTestModel {
    async fn complete(
        &self,
        _request: ChatCompletionRequest,
    ) -> anyhow::Result<ChatCompletionResult> {
        match self.failure_mode {
            FailureMode::NormalizedTimeout => Err(
                zen_agent_domain::NormalizedProviderError::timeout("provider request timed out")
                    .into(),
            ),
            FailureMode::Unknown => Err(anyhow::anyhow!("socket exploded")),
        }
    }

    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        ChatModelCapabilityMetadata {
            provider: self.provider.clone(),
            model: self.model.clone(),
            streaming_state: "supported".to_owned(),
            streaming_unsupported_reason: None,
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
            max_context_units: Some(8_000),
        }
    }
}

#[async_trait]
impl ChatModelPort for MetadataTestModel {
    async fn complete(
        &self,
        _request: ChatCompletionRequest,
    ) -> anyhow::Result<ChatCompletionResult> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant("metadata-ok"),
            },
        })
    }

    fn provider_label(&self) -> String {
        self.provider.clone()
    }

    fn model_label(&self) -> String {
        self.model.clone()
    }

    fn supports_tools(&self) -> bool {
        self.supports_tools
    }

    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        ChatModelCapabilityMetadata {
            provider: self.provider.clone(),
            model: self.model.clone(),
            streaming_state: self.streaming_state.clone(),
            streaming_unsupported_reason: self.streaming_unsupported_reason.clone(),
            tool_calls_state: self.tool_calls_state.clone(),
            tool_calls_unsupported_reason: self.tool_calls_unsupported_reason.clone(),
            max_context_units: self.max_context_units,
        }
    }

    fn max_context_units(&self) -> Option<u32> {
        self.max_context_units
    }
}

#[async_trait]
impl ChatModelPort for ProviderUsageStreamingModel {
    async fn complete(
        &self,
        _request: ChatCompletionRequest,
    ) -> anyhow::Result<ChatCompletionResult> {
        Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant("complete fallback should not run"),
            },
        })
    }

    async fn stream(&self, _request: ChatCompletionRequest) -> anyhow::Result<ChatModelStream> {
        Ok(Box::pin(tokio_stream::iter(vec![
            Ok(ChatModelStreamEvent::MessageStarted),
            Ok(ChatModelStreamEvent::AssistantTextDelta {
                delta: "provider-cost-ok".to_owned(),
            }),
            Ok(ChatModelStreamEvent::ThinkingDelta {
                delta: "hidden diagnostics reasoning".to_owned(),
            }),
            Ok(ChatModelStreamEvent::Usage {
                input_tokens: Some(11),
                output_tokens: Some(7),
                total_tokens: Some(18),
            }),
            Ok(ChatModelStreamEvent::MessageEnded {
                finish_reason: Some("stop".to_owned()),
            }),
        ])))
    }

    fn supports_streaming(&self) -> bool {
        true
    }

    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        ChatModelCapabilityMetadata {
            provider: "cost-test".to_owned(),
            model: "stream-model".to_owned(),
            streaming_state: "supported".to_owned(),
            streaming_unsupported_reason: None,
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
            max_context_units: Some(8_000),
        }
    }
}

#[async_trait]
impl ChatModelPort for HighProviderUsageStreamingModel {
    async fn complete(
        &self,
        _request: ChatCompletionRequest,
    ) -> anyhow::Result<ChatCompletionResult> {
        Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant("complete fallback should not run"),
            },
        })
    }

    async fn stream(&self, _request: ChatCompletionRequest) -> anyhow::Result<ChatModelStream> {
        Ok(Box::pin(tokio_stream::iter(vec![
            Ok(ChatModelStreamEvent::MessageStarted),
            Ok(ChatModelStreamEvent::AssistantTextDelta {
                delta: "ok".to_owned(),
            }),
            Ok(ChatModelStreamEvent::Usage {
                input_tokens: Some(1_800),
                output_tokens: Some(1),
                total_tokens: Some(1_801),
            }),
            Ok(ChatModelStreamEvent::MessageEnded {
                finish_reason: Some("stop".to_owned()),
            }),
        ])))
    }

    fn supports_streaming(&self) -> bool {
        true
    }

    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        ChatModelCapabilityMetadata {
            provider: "high-usage-test".to_owned(),
            model: "stream-model".to_owned(),
            streaming_state: "supported".to_owned(),
            streaming_unsupported_reason: None,
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
            max_context_units: Some(8_000),
        }
    }
}

#[tokio::test]
async fn planner_pipeline_guard_diagnostics_do_not_expose_request_content() -> Result<()> {
    let (service, session_id) = retry_history::start(PromptTooLongThenSuccessModel::new(1)).await?;
    let sentinel = "M3_PIPELINE_GUARD_SECRET_SENTINEL";
    service
        .session()
        .submit_prompt(session_id.clone(), sentinel.to_owned())
        .await?;
    let diagnostics = service
        .session()
        .inspect_session(session_id, 0, 128)
        .await?;

    let guards = diagnostics
        .runtime_events
        .iter()
        .filter(|event| event.event_kind == "ContextFinalGuardEvaluated")
        .collect::<Vec<_>>();
    assert_eq!(guards.len(), 2);
    assert!(guards.iter().all(|event| {
        event.payload_json.contains("estimated_input_units")
            && event.payload_json.contains("hard_input_limit_units")
            && !event.payload_json.contains(sentinel)
    }));
    let context = diagnostics
        .runtime_events
        .iter()
        .find(|event| event.event_kind == "ContextSignalEmitted")
        .expect("context signal evidence");
    for field in [
        "reduction_applied_stages",
        "reduction_skipped_stages",
        "reduction_degraded_reasons",
        "reduction_stage_remeasure_count",
        "reduction_final_estimated_input_units",
    ] {
        assert!(context.payload_json.contains(field));
    }
    assert!(context.payload_json.contains("provisional_request_view"));
    assert!(!context.payload_json.contains(sentinel));
    Ok(())
}

#[tokio::test]
async fn blocked_final_guard_is_visible_in_session_diagnostics() -> Result<()> {
    let db_url = temp_db_url("m3-blocked-final-guard");
    let calls = Arc::new(AtomicUsize::new(0));
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(db_url)
        .with_frontier_release_default(FrontierRuntimeMode::Legacy)
        .build_with_chat_model(BlockedFinalGuardModel {
            calls: calls.clone(),
        })
        .await?
        .app;
    let started = service.session().start_session().await?;
    assert!(service
        .session()
        .submit_prompt(started.session_id.clone(), "bounded".to_owned())
        .await
        .is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let diagnostics = service
        .session()
        .inspect_session(started.session_id, 0, 128)
        .await?;
    assert!(diagnostics.runtime_events.iter().any(|event| {
        event.event_kind == "ContextFinalGuardEvaluated"
            && event.payload_json.contains("envelope_invalid")
            && event
                .payload_json
                .contains(r#""provider_call_allowed":false"#)
    }));
    Ok(())
}

#[tokio::test]
async fn prompt_too_long_triggers_single_reactive_retry_without_tool_or_approval_side_effects(
) -> Result<()> {
    let model = PromptTooLongThenSuccessModel::new(1);
    let (service, session_id) = retry_history::start(model.clone()).await?;
    let result = service
        .session()
        .submit_prompt(session_id.clone(), "continue".to_owned())
        .await?;
    let diagnostics = service
        .session()
        .inspect_session(session_id, 0, 128)
        .await?;

    assert_eq!(result.task_lifecycle_state, "COMPLETED");
    assert_eq!(model.call_count(), 2);
    assert!(diagnostics.runtime_events.iter().any(|event| {
        event.event_kind == "ProviderErrorClassified"
            && event.payload_json.contains("prompt_too_long")
    }));
    let retries = diagnostics
        .runtime_events
        .iter()
        .filter(|event| event.event_kind == "ReactiveRetryAttemptRecorded")
        .map(|event| {
            serde_json::from_str::<zen_agent_domain::ReactiveRetryAttemptRecordedPayload>(
                &event.payload_json,
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(retries.len(), 2);
    assert_eq!(retries[0].result_state, "prepared");
    assert_eq!(retries[1].result_state, "succeeded");
    assert_eq!(retries[0].retry_attempt_id, retries[1].retry_attempt_id);
    for retry in &retries {
        assert_eq!(retry.attempt_no, 1);
        assert!(retry.before_checkpoint_id.is_none());
        assert!(retry.after_checkpoint_id.is_none());
        assert!(retry.input_units_after > 0);
        assert!(u64::from(retry.input_units_after) * 5 <= u64::from(retry.input_units_before) * 4);
    }
    assert_eq!(diagnostics.latest_retry_state.as_deref(), Some("succeeded"));
    assert_eq!(
        diagnostics.latest_retry_attempt_id.as_ref(),
        Some(&retries[1].retry_attempt_id)
    );
    assert_eq!(
        diagnostics.latest_retry_input_units_before,
        Some(retries[1].input_units_before)
    );
    assert_eq!(
        diagnostics.latest_retry_input_units_after,
        Some(retries[1].input_units_after)
    );
    // Normal replay owns the completed turn. The transient retry must neither
    // replace that checkpoint nor extend it over the current prompt.
    let checkpoint = diagnostics
        .latest_checkpoint_id
        .as_deref()
        .expect("history");
    assert_eq!(
        diagnostics.latest_checkpoint_layer.as_deref(),
        Some("session_memory_checkpoint")
    );
    assert_eq!(diagnostics.latest_checkpoint_source_sequence_start, Some(2));
    assert_eq!(diagnostics.latest_checkpoint_source_sequence_end, Some(3));
    assert!(diagnostics
        .latest_checkpoint_gap
        .is_some_and(|gap| gap >= 0));
    assert!(!diagnostics.runtime_events.iter().any(|event| matches!(
        event.event_kind.as_str(),
        "ToolCallRequested" | "ToolCallStarted" | "ToolCallCompleted" | "ApprovalRequired"
    )));
    assert!(!diagnostics
        .latest_compression_summary
        .as_deref()
        .unwrap_or("")
        .contains("raw transcript"));
    assert!(diagnostics.latest_approval.is_none());

    let readiness = service
        .get_readiness(zen_agent_app::ReadinessRequest {
            session_id: Some(diagnostics.session.session_id),
            prompt_text: Some("next".to_owned()),
            ..Default::default()
        })
        .await?;
    let prompt = readiness
        .checks
        .iter()
        .find(|check| check.check_id == "prompt.context")
        .expect("prompt context evidence");
    let evidence: serde_json::Value = serde_json::from_str(&prompt.evidence_json)?;
    assert_eq!(evidence["latest_retry_state"], "succeeded");
    assert_eq!(evidence["reactive_retry_available"], true);
    assert_eq!(evidence["latest_checkpoint_id"], checkpoint);
    assert_eq!(diagnostics.reactive_retry_available, Some(true));
    assert_eq!(model.call_count(), 2);
    Ok(())
}

#[tokio::test]
async fn diagnostics_surface_active_provider_and_model_from_chat_model_metadata() -> Result<()> {
    let db_url = temp_db_url("provider-metadata");
    let service = build_test_app_with_database_url_and_chat_model(
        &db_url,
        MetadataTestModel {
            provider: "test-provider".to_owned(),
            model: "test-model".to_owned(),
            supports_tools: true,
            streaming_state: "supported".to_owned(),
            streaming_unsupported_reason: None,
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
            max_context_units: Some(8_000),
            calls: Arc::new(AtomicUsize::new(0)),
        },
    )
    .await?;
    let started = service.session().start_session().await?;
    service
        .session()
        .submit_prompt(started.session_id.clone(), "hello metadata".to_owned())
        .await?;

    let snapshot = service
        .session()
        .inspect_session(started.session_id, 0, 16)
        .await?;

    assert_eq!(snapshot.active_provider.as_deref(), Some("test-provider"));
    assert_eq!(snapshot.active_model.as_deref(), Some("test-model"));
    assert_eq!(
        snapshot.active_tool_calls_state.as_deref(),
        Some("supported")
    );
    assert_eq!(
        snapshot.active_streaming_state.as_deref(),
        Some("supported")
    );
    assert_eq!(snapshot.active_max_context_units, Some(8_000));
    assert!(snapshot.runtime_events.iter().any(|event| {
        event.event_kind == "ModelCallStarted"
            && event
                .payload_json
                .contains("\"provider\":\"test-provider\"")
            && event.payload_json.contains("\"model\":\"test-model\"")
            && event
                .payload_json
                .contains("\"tool_calls_state\":\"supported\"")
            && event.payload_json.contains("\"max_context_units\":8000")
    }));
    Ok(())
}

#[tokio::test]
async fn diagnostics_classify_unsupported_provider_capability_before_model_call() -> Result<()> {
    let calls = Arc::new(AtomicUsize::new(0));
    let db_url = temp_db_url("unsupported-capability");
    let service = build_test_app_with_database_url_and_chat_model(
        &db_url,
        MetadataTestModel {
            provider: "test-provider".to_owned(),
            model: "tool-less-model".to_owned(),
            supports_tools: false,
            streaming_state: "supported".to_owned(),
            streaming_unsupported_reason: None,
            tool_calls_state: "unsupported".to_owned(),
            tool_calls_unsupported_reason: Some("model_unsupported".to_owned()),
            max_context_units: Some(4096),
            calls: calls.clone(),
        },
    )
    .await?;
    let started = service.session().start_session().await?;
    let error = service
        .session()
        .submit_prompt(started.session_id.clone(), "hello unsupported".to_owned())
        .await
        .expect_err("tool-less model should fail before provider call");

    assert!(error
        .to_string()
        .contains("tool calls unsupported for active model test-provider/tool-less-model"));
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    let snapshot = service
        .session()
        .inspect_session(started.session_id, 0, 16)
        .await?;
    assert_eq!(
        snapshot.latest_provider_error_category.as_deref(),
        Some("unsupported_capability")
    );
    assert_eq!(snapshot.active_model.as_deref(), Some("tool-less-model"));
    assert_eq!(
        snapshot.active_tool_calls_state.as_deref(),
        Some("unsupported")
    );
    assert_eq!(
        snapshot.active_tool_calls_unsupported_reason.as_deref(),
        Some("model_unsupported")
    );
    assert!(snapshot.runtime_events.iter().any(|event| {
        event.event_kind == "ProviderErrorClassified"
            && event
                .payload_json
                .contains("\"category\":\"unsupported_capability\"")
            && event.payload_json.contains("\"operator_note\"")
    }));
    Ok(())
}

#[tokio::test]
async fn diagnostics_project_normalized_provider_error_note_and_owner() -> Result<()> {
    let db_url = temp_db_url("normalized-provider-error");
    let service = build_test_app_with_database_url_and_chat_model(
        &db_url,
        FailingMetadataTestModel {
            provider: "test-provider".to_owned(),
            model: "test-model".to_owned(),
            failure_mode: FailureMode::NormalizedTimeout,
        },
    )
    .await?;
    let started = service.session().start_session().await?;
    let error = service
        .session()
        .submit_prompt(started.session_id.clone(), "hello error".to_owned())
        .await
        .expect_err("timeout model should fail");
    assert!(error.to_string().contains("provider request timed out"));

    let snapshot = service
        .session()
        .inspect_session(started.session_id, 0, 16)
        .await?;
    assert_eq!(
        snapshot.latest_provider_error_category.as_deref(),
        Some("timeout")
    );
    assert_eq!(
        snapshot.latest_provider_error_provider.as_deref(),
        Some("test-provider")
    );
    assert_eq!(
        snapshot.latest_provider_error_model.as_deref(),
        Some("test-model")
    );
    assert!(snapshot
        .latest_provider_error_note
        .as_deref()
        .unwrap_or("")
        .contains("timeout_secs"));
    assert!(snapshot.runtime_events.iter().any(|event| {
        event.event_kind == "ProviderErrorClassified"
            && event.payload_json.contains("\"operator_note\"")
    }));
    assert_eq!(
        snapshot.latest_failure_chain.as_deref(),
        Some(
            "latest_failure_chain: provider_error: timeout provider=test-provider model=test-model note=Retry or increase timeout_secs if the provider is healthy."
        )
    );
    Ok(())
}

#[tokio::test]
async fn diagnostics_fallback_unknown_provider_error_is_still_operator_visible() -> Result<()> {
    let db_url = temp_db_url("unknown-provider-error");
    let service = build_test_app_with_database_url_and_chat_model(
        &db_url,
        FailingMetadataTestModel {
            provider: "test-provider".to_owned(),
            model: "test-model".to_owned(),
            failure_mode: FailureMode::Unknown,
        },
    )
    .await?;
    let started = service.session().start_session().await?;
    let error = service
        .session()
        .submit_prompt(started.session_id.clone(), "hello unknown".to_owned())
        .await
        .expect_err("unknown provider error should fail");
    assert!(error.to_string().contains("socket exploded"));

    let snapshot = service
        .session()
        .inspect_session(started.session_id, 0, 16)
        .await?;
    assert_eq!(
        snapshot.latest_provider_error_category.as_deref(),
        Some("unknown_provider_error")
    );
    assert!(snapshot
        .latest_provider_error_message
        .as_deref()
        .unwrap_or("")
        .contains("socket exploded"));
    assert!(snapshot
        .latest_provider_error_note
        .as_deref()
        .unwrap_or("")
        .contains("Inspect provider logs"));
    Ok(())
}

#[tokio::test]
async fn inspect_session_surfaces_latest_experience_extraction_status() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "hello learning diagnostics".to_owned(),
        )
        .await?;

    let snapshot = service
        .session()
        .inspect_session(started.session_id, 0, 16)
        .await?;

    assert_eq!(
        snapshot.latest_experience_extraction_status.as_deref(),
        Some("EXTRACTED")
    );
    assert_eq!(
        snapshot.latest_experience_outcome.as_deref(),
        Some("SUCCEEDED")
    );
    assert!(snapshot.latest_experience_summary.is_some());
    Ok(())
}

#[tokio::test]
async fn inspect_session_surfaces_profile_context_evidence() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "concise implementation plan".to_owned(),
        )
        .await?;
    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "another concise implementation plan".to_owned(),
        )
        .await?;
    service
        .session()
        .submit_prompt(started.session_id.clone(), "use profile".to_owned())
        .await?;

    let diagnostics = service
        .session()
        .inspect_session(started.session_id, 0, 32)
        .await?;
    assert_eq!(diagnostics.profile_context_state.as_deref(), Some("OK"));
    assert_eq!(diagnostics.profile_context_count, Some(1));
    Ok(())
}

#[tokio::test]
async fn inspect_session_surfaces_latest_skill_candidate_evidence() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "Create a concise implementation plan for cargo test validation".to_owned(),
        )
        .await?;
    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "Create a concise implementation plan for workspace validation".to_owned(),
        )
        .await?;

    let diagnostics = service
        .session()
        .inspect_session(started.session_id, 0, 32)
        .await?;
    assert_eq!(
        diagnostics.latest_skill_candidate_state.as_deref(),
        Some("NEEDS_REVIEW")
    );
    assert_eq!(
        diagnostics.latest_skill_candidate_risk_label.as_deref(),
        Some("LOW")
    );
    assert!(diagnostics
        .latest_skill_candidate_summary
        .as_deref()
        .unwrap_or_default()
        .contains("Concise"));
    Ok(())
}

#[tokio::test]
async fn inspect_session_surfaces_learning_intent_review_and_route_evidence() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    service.session().submit_prompt(
            started.session_id.clone(),
            "\nLEARNING_INTENT: kind=PROFILE_FACT_UPDATE; confidence=88; risk=LOW; dedupe=profile:preference.output.concise_plans; content=Prefer concise implementation plans.".to_owned(),
        )
        .await?;

    let pending = service
        .session()
        .inspect_session(started.session_id.clone(), 0, 32)
        .await?;
    assert_eq!(pending.learning_intent_count, Some(1));
    assert_eq!(pending.pending_learning_intent_count, Some(1));
    assert_eq!(
        pending.latest_learning_intent_kind.as_deref(),
        Some("PROFILE_FACT_UPDATE")
    );
    assert_eq!(
        pending.latest_learning_intent_state.as_deref(),
        Some("PENDING_REVIEW")
    );

    let intent = service
        .learning()
        .list_learning_intents("default".to_owned(), Some("PENDING_REVIEW".to_owned()), 10)
        .await?
        .into_iter()
        .next()
        .expect("learning intent");
    service
        .learning()
        .review_learning_intent(
            intent.learning_intent_id.clone(),
            "APPROVED".to_owned(),
            "operator:test".to_owned(),
            "approve profile fact".to_owned(),
        )
        .await?;
    service
        .learning()
        .route_learning_intent(
            intent.learning_intent_id,
            "operator:test".to_owned(),
            "route profile fact".to_owned(),
        )
        .await?;

    let routed = service
        .session()
        .inspect_session(started.session_id, 0, 32)
        .await?;
    assert_eq!(routed.learning_intent_count, Some(1));
    assert_eq!(routed.pending_learning_intent_count, Some(0));
    assert_eq!(
        routed.latest_learning_intent_state.as_deref(),
        Some("ROUTED")
    );
    assert_eq!(
        routed.latest_learning_route_target.as_deref(),
        Some("PROFILE_FACT")
    );
    assert_eq!(routed.learning_degraded_reason, None);
    Ok(())
}

#[tokio::test]
async fn inspect_session_surfaces_active_skill_version_evidence() -> Result<()> {
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let session = app.session().start_session().await?;
    let imported = seed_and_activate_lifecycle_skill_for_test(&app, &session.session_id).await?;

    app.session()
        .submit_prompt(
            session.session_id.clone(),
            "use lifecycle diagnostics".to_owned(),
        )
        .await?;
    let diagnostics = app
        .session()
        .inspect_session(session.session_id, 0, 64)
        .await?;
    assert_eq!(diagnostics.active_skill_version_count, Some(1));
    assert!(diagnostics
        .latest_active_skill_version_ids
        .contains(&imported.versions[0].skill_version_id));
    assert_eq!(diagnostics.skill_context_state.as_deref(), Some("OK"));
    Ok(())
}

#[tokio::test]
async fn inspect_session_surfaces_lifecycle_filesystem_interop_provenance() -> Result<()> {
    let fixture = DiagnosticsSkillPackageFixture::new("m4-filesystem-interop")?;
    fixture.write_skill(
        "planner",
        r#"---
name: skill.planner
description: Planning package.
version: 1.0.0
category: planning
---
Prefer concise implementation plans.
"#,
    )?;
    let app = fixture.build_service().await?;
    let session = app.session().start_session().await?;
    let imported = app
        .learning()
        .import_filesystem_skill_package(
            "skill.planner".to_owned(),
            "import package for diagnostics".to_owned(),
        )
        .await?
        .expect("imported entry");
    let activated = app
        .learning()
        .activate_skill_version(
            imported.skill_registry_entry_id.clone(),
            imported.versions[0].skill_version_id.clone(),
        )
        .await?
        .expect("activated entry");
    app.learning()
        .export_active_skill_version(
            activated.skill_registry_entry_id.clone(),
            Some("planner-export".to_owned()),
            false,
            "export for diagnostics".to_owned(),
        )
        .await?
        .expect("exported package");

    app.session()
        .submit_prompt(
            session.session_id.clone(),
            "use lifecycle filesystem diagnostics".to_owned(),
        )
        .await?;
    let diagnostics = app
        .session()
        .inspect_session(session.session_id, 0, 64)
        .await?;

    assert_eq!(diagnostics.active_skill_version_count, Some(1));
    assert!(diagnostics
        .latest_active_skill_version_ids
        .contains(&activated.versions[0].skill_version_id));
    assert_eq!(
        diagnostics
            .latest_active_skill_filesystem_provenance_kind
            .as_deref(),
        Some("IMPORTED_PACKAGE")
    );
    assert_eq!(
        diagnostics
            .latest_active_skill_filesystem_package_name
            .as_deref(),
        Some("skill.planner")
    );
    assert_eq!(
        diagnostics
            .latest_active_skill_filesystem_package_path
            .as_deref(),
        Some("skills/planner")
    );
    assert_eq!(
        diagnostics.latest_active_skill_content_hash.as_deref(),
        Some(activated.versions[0].content_hash.as_str())
    );
    assert_eq!(
        diagnostics.latest_exported_skill_package_path.as_deref(),
        Some("skills/planner-export")
    );
    assert!(!diagnostics
        .latest_active_skill_filesystem_package_path
        .as_deref()
        .unwrap_or_default()
        .contains(&fixture.root.to_string_lossy().to_string()));
    Ok(())
}

#[tokio::test]
async fn session_diagnostics_include_tool_catalog_visibility_metadata() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let diagnostics = service
        .session()
        .inspect_session(started.session_id, 0, 20)
        .await?;

    let tool_diagnostics = diagnostics.tool_diagnostics.expect("tool diagnostics");
    assert_eq!(tool_diagnostics.registered_tool_count, 34);
    assert_eq!(tool_diagnostics.visible_tool_count, 11);
    assert_eq!(
        tool_diagnostics
            .tools
            .iter()
            .filter(|tool| tool.name.starts_with("native.git.")
                && !tool.model_visible
                && tool.availability == "setup_needed")
            .count(),
        4
    );
    assert!(tool_diagnostics.tools.iter().any(|tool| {
        tool.name == "memory.recall_on_demand"
            && tool.category == "memory"
            && tool.permission_level == "read"
            && tool.toolset == "memory"
            && tool.requires_approval_hint
            && !tool.is_high_frequency
    }));
    assert!(tool_diagnostics.tools.iter().any(|tool| {
        tool.name == "native.shell.run"
            && tool.permission_level == "execute"
            && tool.requires_approval_hint
    }));
    assert!(tool_diagnostics.tools.iter().any(|tool| {
        tool.name == "native.fs.list"
            && tool.category == "filesystem"
            && tool.permission_level == "read"
            && tool.toolset == "filesystem"
            && tool.visibility_reason_code == "VISIBLE"
    }));
    assert!(tool_diagnostics.tools.iter().any(|tool| {
        tool.name == "native.fs.glob"
            && tool.category == "filesystem"
            && tool.permission_level == "read"
            && tool.toolset == "filesystem"
            && tool.visibility_reason_code == "VISIBLE"
    }));
    assert!(tool_diagnostics.tools.iter().any(|tool| {
        tool.name == "native.fs.grep"
            && tool.category == "filesystem"
            && tool.permission_level == "read"
            && tool.toolset == "filesystem"
            && tool.visibility_reason_code == "VISIBLE"
    }));
    Ok(())
}

#[tokio::test]
async fn aggregated_diagnostics_include_tool_catalog_counts() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    service
        .session()
        .submit_prompt(started.session_id.clone(), "hello diagnostics".to_owned())
        .await?;

    let diagnostics = service
        .diagnostics()
        .inspect_aggregated_diagnostics(zen_agent_app::AggregatedDiagnosticsRequest {
            session_id: Some(started.session_id),
            goal_id: None,
            channel_adapter_id: None,
            limit: 20,
        })
        .await?;

    assert_eq!(diagnostics.tool_registered_count, 34);
    assert_eq!(diagnostics.tool_visible_count, 11);
    assert_eq!(diagnostics.tool_conflict_count, 0);
    assert_eq!(
        diagnostics.toolsets,
        vec![
            "agent",
            "core",
            "filesystem",
            "git",
            "history",
            "interaction",
            "knowledge",
            "legacy",
            "memory",
            "shell",
            "skill.discovery",
            "web",
        ]
    );
    Ok(())
}

#[tokio::test]
async fn tool_policy_sandbox_and_budget_events_include_tool_metadata() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.fs.read {\"path\":\"missing.txt\"}".to_owned(),
        )
        .await
        .expect_err("missing file should fail after recording metadata evidence");

    let events = service
        .session()
        .list_runtime_events_after(started.session_id, 0)
        .await?;
    let policy = events
        .iter()
        .find(|event| event.event_kind == "PolicyDecisionRecorded")
        .expect("policy decision");
    assert!(policy
        .payload_json
        .contains("\"tool_category\":\"filesystem\""));
    assert!(policy
        .payload_json
        .contains("\"tool_permission_level\":\"read\""));
    assert!(policy
        .payload_json
        .contains("\"tool_toolset\":\"filesystem\""));

    let sandbox = events
        .iter()
        .find(|event| event.event_kind == "SandboxProfileSelected")
        .expect("sandbox selected");
    assert!(sandbox
        .payload_json
        .contains("\"required_sandbox_capabilities\":[\"workspace_read\"]"));

    let budget = events
        .iter()
        .find(|event| event.event_kind == "BudgetCharged");
    assert!(
        budget.is_none(),
        "failed tool before success should not charge budget"
    );
    Ok(())
}

#[tokio::test]
async fn list_and_glob_policy_sandbox_events_include_filesystem_metadata() -> Result<()> {
    let workspace = unique_workspace("app-fs-metadata")?;
    std::fs::write(workspace.join("a.rs"), "a")?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace)
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.fs.glob {\"pattern\":\"*.rs\"}".to_owned(),
        )
        .await?;

    let events = service
        .session()
        .list_runtime_events_after(started.session_id, 0)
        .await?;
    let policy = events
        .iter()
        .find(|event| event.event_kind == "PolicyDecisionRecorded")
        .expect("policy decision");
    assert!(policy
        .payload_json
        .contains("\"tool_name\":\"native.fs.glob\""));
    assert!(policy
        .payload_json
        .contains("\"tool_category\":\"filesystem\""));
    assert!(policy
        .payload_json
        .contains("\"tool_permission_level\":\"read\""));

    let sandbox = events
        .iter()
        .find(|event| event.event_kind == "SandboxProfileSelected")
        .expect("sandbox selected");
    assert!(sandbox
        .payload_json
        .contains("\"required_sandbox_capabilities\":[\"workspace_read\"]"));
    Ok(())
}

#[tokio::test]
async fn grep_policy_sandbox_budget_events_include_filesystem_metadata() -> Result<()> {
    let workspace = unique_workspace("app-fs-grep-metadata")?;
    std::fs::write(workspace.join("a.rs"), "needle\n")?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace)
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.fs.grep {\"query\":\"needle\",\"include\":\"*.rs\"}".to_owned(),
        )
        .await?;

    let events = service
        .session()
        .list_runtime_events_after(started.session_id, 0)
        .await?;
    let policy = events
        .iter()
        .find(|event| event.event_kind == "PolicyDecisionRecorded")
        .expect("policy");
    assert!(policy
        .payload_json
        .contains("\"tool_name\":\"native.fs.grep\""));
    assert!(policy
        .payload_json
        .contains("\"tool_category\":\"filesystem\""));
    assert!(policy
        .payload_json
        .contains("\"tool_permission_level\":\"read\""));

    let sandbox = events
        .iter()
        .find(|event| event.event_kind == "SandboxProfileSelected")
        .expect("sandbox");
    assert!(sandbox
        .payload_json
        .contains("\"required_sandbox_capabilities\":[\"workspace_read\"]"));

    let budget = events
        .iter()
        .find(|event| event.event_kind == "BudgetCharged")
        .expect("budget");
    assert!(budget
        .payload_json
        .contains("\"tool_toolset\":\"filesystem\""));
    assert!(budget
        .payload_json
        .contains("\"default_compaction_rule\":\"filesystem_grep_summary\""));
    Ok(())
}

#[tokio::test]
async fn grep_large_output_evidence_reaches_session_diagnostics() -> Result<()> {
    let workspace = unique_workspace("app-fs-grep-diagnostics")?;
    let line = format!("needle {}\n", "context ".repeat(32));
    std::fs::write(workspace.join("main.rs"), line.repeat(100))?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace)
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let reply = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.fs.grep {\"query\":\"needle\",\"include\":\"*.rs\",\"limit\":50}"
                .to_owned(),
        )
        .await?;
    let tool_calls = service
        .task()
        .list_task_tool_calls(reply.task_id.clone())
        .await?;
    let projection = service
        .task()
        .get_tool_output_projection(tool_calls[0].tool_call_id.clone())
        .await?
        .expect("tool projection");
    let compacted: serde_json::Value = serde_json::from_str(&projection.compacted_output_json)?;
    let diagnostics = service
        .session()
        .inspect_session(started.session_id, 0, 64)
        .await?;

    assert_eq!(projection.evidence.rule.as_str(), "json_field_prune");
    assert_eq!(compacted["summary_kind"], "filesystem_grep_summary");
    assert!(
        diagnostics
            .latest_tool_compaction_original_bytes
            .unwrap_or_default()
            > 0
    );
    assert!(
        diagnostics
            .latest_tool_compaction_compacted_bytes
            .unwrap_or_default()
            > 0
    );
    assert_eq!(
        diagnostics.latest_budget_default_compaction_rule.as_deref(),
        Some("filesystem_grep_summary")
    );
    Ok(())
}

#[tokio::test]
async fn budget_charge_event_includes_tool_metadata_after_success() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.echo {\"text\":\"metadata\"}".to_owned(),
        )
        .await?;

    let events = service
        .session()
        .list_runtime_events_after(started.session_id, 0)
        .await?;
    let budget = events
        .iter()
        .find(|event| event.event_kind == "BudgetCharged")
        .expect("budget charged");
    assert!(budget.payload_json.contains("\"tool_toolset\":\"core\""));
    assert!(budget
        .payload_json
        .contains("\"tool_source\":\"static_builtin\""));
    Ok(())
}

#[tokio::test]
async fn session_diagnostics_project_latest_tool_metadata_evidence() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.echo {\"text\":\"metadata\"}".to_owned(),
        )
        .await?;

    let diagnostics = service
        .session()
        .inspect_session(started.session_id, 0, 64)
        .await?;

    assert_eq!(
        diagnostics.latest_policy_tool_category.as_deref(),
        Some("system")
    );
    assert_eq!(
        diagnostics.latest_policy_tool_permission_level.as_deref(),
        Some("none")
    );
    assert_eq!(
        diagnostics.latest_policy_tool_toolset.as_deref(),
        Some("core")
    );
    assert_eq!(
        diagnostics.latest_sandbox_tool_toolset.as_deref(),
        Some("core")
    );
    assert_eq!(
        diagnostics.latest_budget_tool_toolset.as_deref(),
        Some("core")
    );
    assert_eq!(
        diagnostics.latest_budget_default_compaction_rule.as_deref(),
        Some("builtin_default")
    );
    Ok(())
}

async fn seed_and_activate_lifecycle_skill_for_test(
    app: &zen_agent_app::ZenAgentApp,
    session_id: &str,
) -> Result<zen_agent_app::SkillRegistryEntrySnapshot> {
    app.session()
        .submit_prompt(
            session_id.to_owned(),
            "Create a concise implementation plan for cargo test validation".to_owned(),
        )
        .await?;
    app.session()
        .submit_prompt(
            session_id.to_owned(),
            "Create a concise implementation plan for workspace validation".to_owned(),
        )
        .await?;

    let mut candidates = app
        .learning()
        .list_skill_candidates(Some("NEEDS_REVIEW".to_owned()), 20)
        .await?;
    let accepted = app
        .learning()
        .accept_skill_candidate(
            candidates.remove(0).skill_candidate_id,
            "accepted for lifecycle import".to_owned(),
        )
        .await?
        .expect("accepted");
    let imported = app
        .learning()
        .import_skill_candidate(
            accepted.skill_candidate_id,
            "import accepted candidate".to_owned(),
        )
        .await?
        .expect("imported");
    app.learning()
        .activate_skill_version(
            imported.skill_registry_entry_id.clone(),
            imported.versions[0].skill_version_id.clone(),
        )
        .await?
        .expect("activated");
    Ok(imported)
}

async fn hook_fixture_store(url: &str) -> Result<SqliteRuntimeStateStore> {
    SqliteRuntimeStateStore::connect_v0200_fenced(
        std::path::Path::new(url.strip_prefix("sqlite://").expect("fixture sqlite path")),
        zen_agent_domain::ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
    )
    .await
}

fn temp_db_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "zen-agent-diagnostics-{name}-{}.sqlite3",
        uuid::Uuid::new_v4()
    ));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}

#[tokio::test]
async fn feishu_callback_invalid_signature_records_redacted_callback_evidence() -> Result<()> {
    let database_url = temp_db_url("feishu-callback-invalid-signature");
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(database_url.clone())
        .build_app()
        .await?;
    service.channel().ensure_builtin_channel_seeds().await?;
    service
        .channel()
        .enable_channel_by_adapter_id("feishu.default")
        .await?;
    service
        .channel()
        .upsert_feishu_channel_config(feishu_readiness_config("feishu.default"))
        .await?;

    let result = service
        .channel()
        .submit_feishu_callback_ingress(
            zen_agent_app::FeishuCallbackIngressRequest {
                adapter_id: "feishu.default".to_owned(),
                raw_body: br#"{"encrypt":"redacted"}"#.to_vec(),
                headers: Default::default(),
                received_at: OffsetDateTime::now_utc(),
            },
            &InvalidSignatureVerifier,
        )
        .await?;

    assert_eq!(result.http_status_hint, 400);
    assert_eq!(
        result.reason_code.as_deref(),
        Some("channel.feishu.callback.signature_rejected")
    );

    let store = SqliteRuntimeStateStore::connect(&database_url).await?;
    let evidence = store
        .get_latest_feishu_callback_evidence("feishu.default")
        .await?
        .expect("callback evidence");
    assert_eq!(
        evidence.reason_code,
        FeishuChannelReasonCode::CallbackSignatureRejected
    );
    let serialized = serde_json::to_string(&evidence)?;
    assert!(!serialized.contains("redacted\"}"));
    assert!(!serialized.contains("verification_token"));
    assert!(!serialized.contains("encrypt_key"));
    Ok(())
}

#[derive(Clone)]
struct InvalidSignatureVerifier;

#[async_trait]
impl FeishuCallbackVerifierPort for InvalidSignatureVerifier {
    async fn verify_and_normalize(
        &self,
        request: FeishuCallbackVerificationRequest,
    ) -> Result<FeishuCallbackVerificationResult> {
        Ok(FeishuCallbackVerificationResult {
            disposition: FeishuCallbackHandlerDisposition::Rejected {
                reason_code: FeishuChannelReasonCode::CallbackSignatureRejected,
                message: "signature rejected".to_owned(),
            },
            evidence: FeishuCallbackEvidence {
                evidence_id: Uuid::new_v4().to_string(),
                adapter_id: request.adapter_id,
                state: FeishuChannelReadinessState::Blocked,
                reason_code: FeishuChannelReasonCode::CallbackSignatureRejected,
                event_id_summary: "evt:***invalid".to_owned(),
                payload_hash_summary:
                    "sha256:eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee"
                        .to_owned(),
                redaction_marker: "redacted:feishu-callback:v1".to_owned(),
                message: Some("signature rejected".to_owned()),
                observed_at: request.received_at,
            },
            receipt: None,
        })
    }
}

fn write_remote_registry_fixture_index() -> Result<std::path::PathBuf> {
    let dir = std::env::temp_dir().join(format!(
        "zen-agent-remote-registry-{}",
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&dir)?;
    let index = dir.join("registry-index.json");
    std::fs::write(
        &index,
        r#"{"entries":[{"entry_id":"skill.docs-search","kind":"skill_package","name":"Docs Search","summary":"Search docs.","publisher":"docs-team","version":"1.0.0","digest_algorithm":"sha256","digest":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","license":"MIT"}]}"#,
    )?;
    Ok(index)
}

fn hook_definition_for_diagnostics(
    id: &str,
    name: &str,
    lifecycle_event: HookLifecycleEvent,
    action_kind: HookActionKind,
    credential_refs: Vec<CredentialReference>,
) -> Result<HookDefinition> {
    HookDefinition::new(
        HookId::new_for_test(id)?,
        HookName::new(name)?,
        if action_kind == HookActionKind::AuditOnly {
            HookSourceKind::Service
        } else {
            HookSourceKind::Plugin
        },
        if action_kind == HookActionKind::AuditOnly {
            "service.default".to_owned()
        } else {
            "plugin.external".to_owned()
        },
        vec![lifecycle_event],
        action_kind,
        HookState::Enabled,
        HookTrustState::Trusted,
        None,
        credential_refs,
        None,
    )
}

fn external_hook_definition_for_diagnostics(
    id: &str,
    name: &str,
    lifecycle_event: HookLifecycleEvent,
    action_kind: HookActionKind,
    credential_refs: Vec<CredentialReference>,
) -> Result<HookDefinition> {
    HookDefinition::new(
        HookId::new_for_test(id)?,
        HookName::new(name)?,
        HookSourceKind::Plugin,
        "plugin.untrusted".to_owned(),
        vec![lifecycle_event],
        action_kind,
        HookState::Enabled,
        HookTrustState::Trusted,
        None,
        credential_refs,
        None,
    )
}

fn hook_trust_policy(
    id: &str,
    source_id: &str,
    readiness_state: ExternalSourceTrustReadinessState,
    allowed_credential_scopes: Vec<CredentialScope>,
) -> Result<ExternalSourceTrustPolicy> {
    ExternalSourceTrustPolicy::new(
        ExternalSourceTrustPolicyId::new_for_test(id)?,
        ExternalSourceKind::Hook,
        ExternalSourceId::new(source_id)?,
        allowed_credential_scopes,
        vec![ToolPermissionLevel::Read],
        vec![SourceTransport::Local],
        false,
        false,
        SecretInjectionMode::EnvReferenceOnly,
        SourceDiagnosticsVisibility::RedactedSummary,
        TrustApprovalRequirement::Default,
        Some("credential_refs_redacted".to_owned()),
        readiness_state,
    )
}

fn mcp_trust_policy(
    id: &str,
    source_id: &str,
    readiness_state: ExternalSourceTrustReadinessState,
) -> Result<ExternalSourceTrustPolicy> {
    ExternalSourceTrustPolicy::new(
        ExternalSourceTrustPolicyId::new_for_test(id)?,
        ExternalSourceKind::Mcp,
        ExternalSourceId::new(source_id)?,
        vec![CredentialScope::Mcp],
        vec![ToolPermissionLevel::Read],
        vec![SourceTransport::Stdio],
        false,
        true,
        SecretInjectionMode::EnvReferenceOnly,
        SourceDiagnosticsVisibility::RedactedSummary,
        TrustApprovalRequirement::Default,
        Some("credential_refs_redacted".to_owned()),
        readiness_state,
    )
}

fn mcp_trust_policy_with_transport(
    policy_id: &str,
    source_id: &str,
    transport: SourceTransport,
    allow_network_egress: bool,
    readiness_state: ExternalSourceTrustReadinessState,
) -> Result<ExternalSourceTrustPolicy> {
    ExternalSourceTrustPolicy::new(
        ExternalSourceTrustPolicyId::new_for_test(policy_id)?,
        ExternalSourceKind::Mcp,
        ExternalSourceId::new(source_id)?,
        vec![CredentialScope::Mcp],
        vec![ToolPermissionLevel::Read],
        vec![transport],
        allow_network_egress,
        transport == SourceTransport::Stdio,
        SecretInjectionMode::EnvReferenceOnly,
        SourceDiagnosticsVisibility::RedactedSummary,
        Some(TrustApprovalRequirement::Default),
        Some("mcp-redaction".to_owned()),
        readiness_state,
    )
}

#[derive(Clone, Default)]
struct RecordingHookLifecycleObserver {
    events: Arc<Mutex<Vec<HookLifecycleEvent>>>,
    fail: bool,
}

impl RecordingHookLifecycleObserver {
    fn failing() -> Self {
        Self {
            events: Arc::new(Mutex::new(Vec::new())),
            fail: true,
        }
    }

    fn events(&self) -> Vec<HookLifecycleEvent> {
        self.events
            .lock()
            .expect("hook lifecycle observer lock poisoned")
            .clone()
    }
}

#[async_trait]
impl HookLifecycleObserverPort for RecordingHookLifecycleObserver {
    async fn observe_lifecycle_event(
        &self,
        request: HookLifecycleObservationRequest,
    ) -> Result<HookLifecycleObservationSnapshot> {
        self.events
            .lock()
            .expect("hook lifecycle observer lock poisoned")
            .push(request.lifecycle_event);
        if self.fail {
            anyhow::bail!("forced hook lifecycle observer failure");
        }
        Ok(HookLifecycleObservationSnapshot::from_audit_events(
            request.lifecycle_event,
            vec![],
            0,
        ))
    }
}

async fn create_observe_only_scheduled_automation_goal(
    service: &zen_agent_app::ZenAgentApp,
) -> Result<(String, String)> {
    service
        .autonomy()
        .set_workspace_autonomy_level("default", "OBSERVE_ONLY")
        .await?;
    let goal = service
        .stewardship()
        .create_stewardship_goal(zen_agent_app::CreateStewardshipGoalRequest {
            title: "Scheduled automation diagnostics".to_owned(),
            success_criteria: "Scheduled automation runs are diagnosed.".to_owned(),
            stewardship_scope: "scheduled automation".to_owned(),
        })
        .await?;
    let intent = service
        .stewardship()
        .create_schedule_intent(zen_agent_app::CreateScheduleIntentRequest {
            workspace_id: "default".to_owned(),
            goal_id: Some(goal.goal_id.clone()),
            natural_language: "daily at 09:00 UTC observe scheduled automation".to_owned(),
            target_channel_id: None,
            allowed_tools: vec![],
            required_autonomy_level: "OBSERVE_ONLY".to_owned(),
        })
        .await?;
    service
        .stewardship()
        .approve_schedule_intent(&intent.schedule_intent_id, "operator approved".to_owned())
        .await?
        .expect("approved");
    let activated = service
        .stewardship()
        .activate_schedule_intent(zen_agent_app::ActivateScheduleIntentRequest {
            schedule_intent_id: intent.schedule_intent_id,
            operator_note: "activate scheduled automation".to_owned(),
        })
        .await?;
    Ok((goal.goal_id, activated.watch_trigger_id))
}

async fn force_recurring_trigger_due(db_url: &str, trigger_id: &str) -> Result<OffsetDateTime> {
    let store = SqliteRuntimeStateStore::connect(db_url).await?;
    let mut trigger = store
        .get_watch_trigger(&zen_agent_domain::WatchTriggerId(uuid::Uuid::parse_str(
            trigger_id,
        )?))
        .await?
        .expect("trigger");
    let due = OffsetDateTime::now_utc() - Duration::minutes(5);
    trigger.due_at = Some(due);
    trigger.next_due_at = Some(due);
    store.upsert_watch_trigger(trigger).await?;
    Ok(due)
}

fn unique_workspace(label: &str) -> Result<std::path::PathBuf> {
    let root = std::env::temp_dir().join(format!("zen-agent-{label}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    Ok(root)
}

#[test]
fn provider_profile_readiness_reports_active_profile_and_threshold() {
    let check = zen_agent_app::build_provider_profile_readiness_check_for_test(
        zen_agent_app::ProviderProfileReadinessInput {
            active_profile_name: Some("local-stub".to_owned()),
            provider: Some("stub".to_owned()),
            provider_family: Some("stub".to_owned()),
            api_format: Some("stub".to_owned()),
            api_version: None,
            endpoint_posture: None,
            base_url_host_summary: None,
            credential_ref: None,
            credential_state: None,
            default_model: Some("stub".to_owned()),
            active_model: Some("stub-alt".to_owned()),
            allowed_model_count: 2,
            tool_calls_state: "unsupported".to_owned(),
            streaming_state: "supported".to_owned(),
            max_context_units: Some(4_000),
            auto_compact_threshold: Some(3_000),
            readiness_state: "ready".to_owned(),
            trust_policy_ref: Some("provider.default".to_owned()),
            trust_policy_state: Some("trusted".to_owned()),
            reason_codes: vec![],
        },
    );

    assert_eq!(check.check_id, "provider_profile.active");
    assert_eq!(check.category, "provider");
    assert_eq!(check.state, "ready");
    assert!(check.evidence_json.contains("local-stub"));
    assert!(check
        .evidence_json
        .contains("\"auto_compact_threshold\":3000"));
}

#[test]
fn provider_profile_readiness_blocks_missing_or_invalid_active_profile() {
    let missing = zen_agent_app::build_provider_profile_readiness_check_for_test(
        zen_agent_app::ProviderProfileReadinessInput {
            active_profile_name: None,
            readiness_state: "blocked".to_owned(),
            reason_codes: vec!["provider_profile.missing_active".to_owned()],
            ..zen_agent_app::ProviderProfileReadinessInput::default()
        },
    );
    assert_eq!(missing.state, "blocked");
    assert_eq!(
        missing.reason_code,
        "readiness.provider_profile.missing_active"
    );
}

#[test]
fn provider_profile_snapshot_includes_anthropic_readiness_metadata() -> anyhow::Result<()> {
    use zen_agent_app::build_provider_profile_snapshot;
    use zen_agent_domain::{
        CredentialReference, ProviderApiFormat, ProviderAuthSource, ProviderModelDescriptor,
        ProviderProfile, ProviderProfileId, ProviderProfileName, ProviderProfileReadinessState,
    };

    let profile = ProviderProfile::new(
        ProviderProfileId::new_for_test("00000000-0000-0000-0000-000000000755")?,
        ProviderProfileName::new("anthropic-default")?,
        "anthropic".to_owned(),
        ProviderApiFormat::AnthropicCompatible,
        ProviderAuthSource::CredentialRef,
        Some(CredentialReference::new("provider.anthropic.default")?),
        Some("https://api.anthropic.com".to_owned()),
        Some("2023-06-01".to_owned()),
        "claude-sonnet".to_owned(),
        "claude-sonnet".to_owned(),
        vec![ProviderModelDescriptor::new(
            "claude-sonnet",
            "Claude Sonnet",
            Some(200_000),
            true,
            false,
        )],
        "supported".to_owned(),
        None,
        "unsupported".to_owned(),
        Some("not_enabled_in_m1".to_owned()),
        200_000,
        160_000,
        ProviderProfileReadinessState::Ready,
        Some("provider.anthropic.default".to_owned()),
    )?;

    let snapshot = build_provider_profile_snapshot(&profile);
    assert_eq!(snapshot.provider_family, "anthropic");
    assert_eq!(snapshot.api_format, "anthropic_compatible");
    assert_eq!(snapshot.api_version.as_deref(), Some("2023-06-01"));
    assert_eq!(snapshot.endpoint_posture, "default_host");
    assert_eq!(
        snapshot.credential_ref.as_deref(),
        Some("provider.anthropic.default")
    );
    Ok(())
}

#[test]
fn provider_profile_anthropic_readiness_metadata_renders_without_side_effects() {
    use zen_agent_app::{
        build_provider_profile_readiness_check_for_test, ProviderProfileReadinessInput,
    };

    let check = build_provider_profile_readiness_check_for_test(ProviderProfileReadinessInput {
        active_profile_name: Some("anthropic-default".to_owned()),
        provider: Some("anthropic".to_owned()),
        provider_family: Some("anthropic".to_owned()),
        api_format: Some("anthropic_compatible".to_owned()),
        api_version: Some("2023-06-01".to_owned()),
        endpoint_posture: Some("default_host".to_owned()),
        base_url_host_summary: Some("api.anthropic.com".to_owned()),
        credential_ref: Some("provider.anthropic.default".to_owned()),
        credential_state: Some("configured".to_owned()),
        default_model: Some("claude-sonnet".to_owned()),
        active_model: Some("claude-sonnet".to_owned()),
        allowed_model_count: 1,
        tool_calls_state: "supported".to_owned(),
        streaming_state: "unsupported".to_owned(),
        max_context_units: Some(200_000),
        auto_compact_threshold: Some(160_000),
        readiness_state: "ready".to_owned(),
        trust_policy_ref: Some("provider.anthropic.default".to_owned()),
        trust_policy_state: Some("trusted".to_owned()),
        reason_codes: vec!["provider.anthropic.profile.ready".to_owned()],
    });

    assert_eq!(check.state, "ready");
    assert_eq!(check.reason_code, "readiness.provider_profile.ready");
    assert!(check
        .evidence_json
        .contains("\"provider_family\":\"anthropic\""));
    assert!(check
        .evidence_json
        .contains("\"api_version\":\"2023-06-01\""));
    assert!(check
        .evidence_json
        .contains("\"endpoint_posture\":\"default_host\""));
    assert!(check.evidence_json.contains("\"side_effects\":\"none\""));
    assert!(!check.evidence_json.contains("sk-ant-live-secret"));
}

fn feishu_readiness_config(adapter_id: &str) -> FeishuChannelConfig {
    let now = OffsetDateTime::now_utc();
    FeishuChannelConfig {
        app_id: None,
        tenant_key: None,
        config_id: FeishuChannelConfigId(Uuid::new_v4()),
        adapter_id: adapter_id.to_owned(),
        tenant_key_summary: "tenant:default".to_owned(),
        app_id_summary: "cli_a***prod".to_owned(),
        app_secret_ref: "credential.channel.feishu.app_secret".to_owned(),
        verification_token_ref: "credential.channel.feishu.verification_token".to_owned(),
        encrypt_key_ref: Some("credential.channel.feishu.encrypt_key".to_owned()),
        encrypted_callback_enabled: true,
        bot_user_id_summary: "ou_***bot".to_owned(),
        base_url_host_summary: "open.feishu.cn".to_owned(),
        callback_public_url_summary: "https://agent.example.com/feishu/callback".to_owned(),
        event_mode: FeishuCallbackEventMode::CallbackHttp,
        enabled_event_types: vec!["im.message.receive_v1".to_owned()],
        allowed_chat_types: vec!["group".to_owned()],
        outbound_text_enabled: true,
        network_egress_policy_ref: Some("trust.channel.feishu.egress".to_owned()),
        trust_policy_ref: Some("trust.channel.feishu.source".to_owned()),
        readiness_state: FeishuChannelReadinessState::Ready,
        reason_code: FeishuChannelReasonCode::ConfigReady,
        created_at: now,
        updated_at: now,
    }
}

fn feishu_readiness_input(
    config: Option<FeishuChannelConfig>,
) -> zen_agent_app::FeishuChannelReadinessInput {
    zen_agent_app::FeishuChannelReadinessInput {
        channel_kind: "FEISHU".to_owned(),
        adapter_id: "feishu.production".to_owned(),
        config,
        credential_refs_present: true,
        callback_url_valid: true,
        encryption_posture_valid: true,
        network_egress_allowed: true,
        trust_policy_state: Some("trusted".to_owned()),
        latest_channel_check_evidence: Some(FeishuChannelCheckEvidence {
            evidence_id: Uuid::new_v4().to_string(),
            adapter_id: "feishu.production".to_owned(),
            state: FeishuChannelReadinessState::Ready,
            reason_code: FeishuChannelReasonCode::ConfigReady,
            transport: "http".to_owned(),
            endpoint_host_summary: "open.feishu.cn".to_owned(),
            credential_ref_summary: vec!["app secret ref:present".to_owned()],
            trust_posture: "trusted".to_owned(),
            network_egress_posture: "allowed".to_owned(),
            redaction_marker: "secret_redacted".to_owned(),
            message: Some("refs present".to_owned()),
            checked_at: OffsetDateTime::now_utc(),
        }),
        latest_callback_evidence: Some(FeishuCallbackEvidence {
            evidence_id: Uuid::new_v4().to_string(),
            adapter_id: "feishu.production".to_owned(),
            state: FeishuChannelReadinessState::Ready,
            reason_code: FeishuChannelReasonCode::ConfigReady,
            event_id_summary: "evt_***".to_owned(),
            payload_hash_summary: "sha256:abc".to_owned(),
            redaction_marker: "secret_redacted".to_owned(),
            message: Some("callback posture ready".to_owned()),
            observed_at: OffsetDateTime::now_utc(),
        }),
    }
}

#[test]
fn feishu_readiness_blocks_missing_config() {
    let check =
        zen_agent_app::build_feishu_channel_readiness_check_for_test(feishu_readiness_input(None));

    assert_eq!(check.check_id, "channel.feishu.production_config");
    assert_eq!(check.category, "channel");
    assert_eq!(check.state, "blocked");
    assert_eq!(check.reason_code, "channel.feishu.config.missing");
    assert!(check.evidence_json.contains("\"config_present\":false"));
}

#[test]
fn feishu_readiness_blocks_missing_credential_refs() {
    let mut config = feishu_readiness_config("feishu.production");
    config.app_secret_ref.clear();
    let mut input = feishu_readiness_input(Some(config));
    input.credential_refs_present = false;

    let check = zen_agent_app::build_feishu_channel_readiness_check_for_test(input);

    assert_eq!(check.state, "blocked");
    assert_eq!(check.reason_code, "channel.feishu.credential.missing");
}

#[test]
fn feishu_readiness_blocks_invalid_callback_summary() {
    let mut config = feishu_readiness_config("feishu.production");
    config.callback_public_url_summary =
        "https://agent.example.com/feishu/callback?token=sk-live-secret".to_owned();
    let mut input = feishu_readiness_input(Some(config));
    input.callback_url_valid = false;

    let check = zen_agent_app::build_feishu_channel_readiness_check_for_test(input);

    assert_eq!(check.state, "blocked");
    assert_eq!(check.reason_code, "channel.feishu.callback.invalid");
    assert!(!check.evidence_json.contains("sk-live-secret"));
    assert!(!check.evidence_json.contains("token="));
}

#[test]
fn feishu_readiness_marks_config_ready_when_required_posture_is_present() {
    let check = zen_agent_app::build_feishu_channel_readiness_check_for_test(
        feishu_readiness_input(Some(feishu_readiness_config("feishu.production"))),
    );

    assert_eq!(check.state, "ready");
    assert_eq!(check.reason_code, "channel.feishu.config.ready");
    assert!(check
        .evidence_json
        .contains("\"outbound_text_enabled\":true"));
    assert!(check.evidence_json.contains("\"side_effects\":\"none\""));
}

#[test]
fn feishu_readiness_evidence_is_redacted() {
    let mut config = feishu_readiness_config("feishu.production");
    config.app_secret_ref = "credential.channel.feishu.app_secret".to_owned();
    let check = zen_agent_app::build_feishu_channel_readiness_check_for_test(
        feishu_readiness_input(Some(config)),
    );

    assert!(check.evidence_json.contains("credential_refs_present"));
    assert!(!check.evidence_json.contains("sk-live-secret"));
    assert!(!check.evidence_json.contains("verification_token="));
    assert!(!check.evidence_json.contains("encrypt_key="));
}

#[tokio::test]
async fn feishu_transport_check_readiness_does_not_run_transport_check() -> Result<()> {
    let db_url = temp_db_url("feishu-transport-check-readiness-no-side-effect");
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(db_url.clone())
        .build_app()
        .await?;
    service.channel().ensure_builtin_channel_seeds().await?;
    service
        .channel()
        .upsert_feishu_channel_config(feishu_readiness_config("feishu.production"))
        .await?;
    let http = ScriptedFeishuHttpClient::new().push_response(FeishuHttpResponse::json(
        200,
        r#"{"code":0,"tenant_access_token":"t-fixture-token"}"#,
    ));
    let adapter = feishu_transport_adapter(http.clone());

    service
        .get_readiness(zen_agent_app::ReadinessRequest::default())
        .await?;

    assert!(adapter.http_calls().is_empty());
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    assert!(store
        .get_latest_feishu_channel_check_evidence("feishu.production")
        .await?
        .is_none());
    Ok(())
}

#[tokio::test]
async fn feishu_transport_check_records_redacted_ready_evidence() -> Result<()> {
    let db_url = temp_db_url("feishu-transport-check-ready");
    let adapter = feishu_transport_adapter(ScriptedFeishuHttpClient::new().push_response(
        FeishuHttpResponse::json(200, r#"{"code":0,"tenant_access_token":"t-fixture-token"}"#),
    ));
    let service = build_app_with_feishu_transport(Some(db_url.clone()), adapter.clone()).await?;
    service.channel().ensure_builtin_channel_seeds().await?;
    service
        .channel()
        .upsert_feishu_channel_config(feishu_readiness_config("feishu.production"))
        .await?;

    let snapshot = service
        .channel()
        .run_feishu_transport_check(zen_agent_app::FeishuTransportCheckRequest {
            adapter_id: "feishu.production".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;

    assert_eq!(snapshot.reason_code, "channel.feishu.delivery.ready");
    assert_eq!(snapshot.endpoint_host_summary, "open.feishu.cn");
    assert_eq!(snapshot.transport, "http");
    let serialized = serde_json::to_string(&snapshot)?;
    assert!(!serialized.contains("t-fixture-token"));
    assert!(!serialized.contains("fixture-app-secret"));
    Ok(())
}

#[tokio::test]
async fn feishu_transport_check_missing_config_records_config_missing() -> Result<()> {
    let adapter = feishu_transport_adapter(ScriptedFeishuHttpClient::new());
    let service = build_app_with_feishu_transport(None, adapter.clone()).await?;
    service.channel().ensure_builtin_channel_seeds().await?;

    let snapshot = service
        .channel()
        .run_feishu_transport_check(zen_agent_app::FeishuTransportCheckRequest {
            adapter_id: "feishu.production".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;

    assert_eq!(
        snapshot.reason_code,
        "channel.feishu.delivery.config_missing"
    );
    assert!(adapter.http_calls().is_empty());
    Ok(())
}

#[tokio::test]
async fn feishu_transport_check_missing_credentials_records_credential_missing() -> Result<()> {
    let adapter = FeishuOutboundTransport::new(
        StaticFeishuOutboundSecretResolver::new(),
        ScriptedFeishuHttpClient::new(),
    );
    let service = build_app_with_feishu_transport(None, adapter.clone()).await?;
    service.channel().ensure_builtin_channel_seeds().await?;
    service
        .channel()
        .upsert_feishu_channel_config(feishu_readiness_config("feishu.production"))
        .await?;

    let snapshot = service
        .channel()
        .run_feishu_transport_check(zen_agent_app::FeishuTransportCheckRequest {
            adapter_id: "feishu.production".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;

    assert_eq!(snapshot.reason_code, "channel.feishu.credential.missing");
    assert!(adapter.http_calls().is_empty());
    Ok(())
}

#[tokio::test]
async fn feishu_transport_check_network_blocked_does_not_call_adapter() -> Result<()> {
    let adapter = feishu_transport_adapter(ScriptedFeishuHttpClient::new());
    let service = build_app_with_feishu_transport(None, adapter.clone()).await?;
    service.channel().ensure_builtin_channel_seeds().await?;
    let mut config = feishu_readiness_config("feishu.production");
    config.network_egress_policy_ref = None;
    service
        .channel()
        .upsert_feishu_channel_config(config)
        .await?;

    let snapshot = service
        .channel()
        .run_feishu_transport_check(zen_agent_app::FeishuTransportCheckRequest {
            adapter_id: "feishu.production".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;

    assert_eq!(
        snapshot.reason_code,
        "channel.feishu.delivery.network_egress_denied"
    );
    assert!(adapter.http_calls().is_empty());
    Ok(())
}

#[tokio::test]
async fn feishu_transport_check_does_not_create_ingress_or_delivery_attempt() -> Result<()> {
    let adapter = feishu_transport_adapter(ScriptedFeishuHttpClient::new().push_response(
        FeishuHttpResponse::json(200, r#"{"code":0,"tenant_access_token":"t-fixture-token"}"#),
    ));
    let service = build_app_with_feishu_transport(None, adapter).await?;
    service.channel().ensure_builtin_channel_seeds().await?;
    service
        .channel()
        .upsert_feishu_channel_config(feishu_readiness_config("feishu.production"))
        .await?;
    service
        .channel()
        .run_feishu_transport_check(zen_agent_app::FeishuTransportCheckRequest {
            adapter_id: "feishu.production".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;

    assert!(service
        .channel()
        .list_channel_delivery_attempts(10)
        .await?
        .is_empty());
    assert!(service
        .channel()
        .list_channel_ingress_diagnostics(Some("feishu.production"), 10)
        .await?
        .is_empty());
    Ok(())
}

fn feishu_transport_adapter(
    http: ScriptedFeishuHttpClient,
) -> FeishuOutboundTransport<StaticFeishuOutboundSecretResolver, ScriptedFeishuHttpClient> {
    FeishuOutboundTransport::new(
        StaticFeishuOutboundSecretResolver::new()
            .with_app_secret("credential.channel.feishu.app_secret", "fixture-app-secret"),
        http,
    )
}

async fn build_app_with_feishu_transport(
    database_url: Option<String>,
    transport: FeishuOutboundTransport<
        StaticFeishuOutboundSecretResolver,
        ScriptedFeishuHttpClient,
    >,
) -> Result<zen_agent_app::ZenAgentApp> {
    let registry = zen_agent_channel_composition::ChannelTransportRegistry::default()
        .with_feishu_outbound_for_test(std::sync::Arc::new(transport));
    let mut builder = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_channel_transport_registry(std::sync::Arc::new(registry));
    if let Some(database_url) = database_url {
        builder = builder.with_database_url(database_url);
    }
    builder.build_app().await
}

#[derive(Clone)]
struct LongToolLoopCanaryModel {
    max_tool_calls: usize,
    output_repeat: usize,
    call_count: Arc<Mutex<usize>>,
}

impl LongToolLoopCanaryModel {
    fn new(max_tool_calls: usize, output_repeat: usize) -> Self {
        Self {
            max_tool_calls,
            output_repeat,
            call_count: Arc::new(Mutex::new(0)),
        }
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
    async fn complete(&self, _request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        let next_call = {
            let mut call_count = self.call_count.lock().expect("call count lock");
            *call_count += 1;
            *call_count
        };

        if next_call <= self.max_tool_calls {
            let payload = serde_json::from_str::<serde_json::Value>(
                &Self::raw_tool_output_for_repeat(self.output_repeat),
            )?["echoed_text"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            return Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::ToolCalls {
                    tool_calls: vec![ModelToolCall {
                        tool_call_id: format!("diagnostics-long-tool-loop-{next_call}"),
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

    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        ChatModelCapabilityMetadata {
            provider: "test".to_owned(),
            model: "long-tool-loop-canary".to_owned(),
            max_context_units: Some(8_000),
            streaming_state: "unsupported".to_owned(),
            streaming_unsupported_reason: Some("test_model_non_streaming".to_owned()),
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
        }
    }

    fn provider_label(&self) -> String {
        "test".to_owned()
    }

    fn model_label(&self) -> String {
        "long-tool-loop-canary".to_owned()
    }

    fn supports_tools(&self) -> bool {
        true
    }
}

fn sample_metric_for_app(
    key: &zen_agent_domain::ReductionMetricsComparabilityKey,
    index: i64,
) -> zen_agent_domain::ReductionInvocationMetricSample {
    zen_agent_domain::ReductionInvocationMetricSample {
        sample_id: format!("app-sample-{index}"),
        task_id: Some(format!("task-{index}")),
        session_id: format!("session-{index}"),
        comparability_key: key.clone(),
        effective_units_before: 7_200,
        effective_units_after: 4_100,
        reduction_apply_mode: zen_agent_domain::ReductionApplyMode::InPlaceMutate,
        reduction_outcome: "applied".to_owned(),
        reduction_stage: "microcompact".to_owned(),
        context_exhausted: false,
        compaction_disabled: false,
        replay_baseline_skipped: false,
        degraded_reason: None,
        recorded_at_unix_secs: index,
    }
}

fn llm_metric_for_app(
    key: &zen_agent_domain::ReductionMetricsComparabilityKey,
    index: i64,
    stage: &str,
    degraded_reason: Option<&str>,
) -> zen_agent_domain::ReductionInvocationMetricSample {
    let mut sample = sample_metric_for_app(key, index);
    sample.reduction_stage = stage.to_owned();
    sample.degraded_reason = degraded_reason.map(str::to_owned);
    sample
}

fn canary_assessment_key(
    workspace_id: &str,
    policy_digest: &str,
    policy_source: zen_agent_domain::ContextPolicySource,
) -> zen_agent_domain::ReductionMetricsComparabilityKey {
    zen_agent_domain::ReductionMetricsComparabilityKey {
        workspace_id: workspace_id.to_owned(),
        policy_digest: policy_digest.to_owned(),
        policy_source,
        provider: "test".to_owned(),
        model: "model-a".to_owned(),
        effective_max_context_units: 10_000,
        invocation_kind: zen_agent_domain::ReductionInvocationKind::SubmitPrompt,
        sample_schema_revision: 1,
    }
}

fn canary_assessment_sample(
    key: &zen_agent_domain::ReductionMetricsComparabilityKey,
    index: i64,
    effective_units_after: u32,
) -> zen_agent_domain::ReductionInvocationMetricSample {
    zen_agent_domain::ReductionInvocationMetricSample {
        sample_id: format!("canary-assessment-sample-{index}"),
        task_id: Some(format!("task-{index}")),
        session_id: format!("session-{index}"),
        comparability_key: key.clone(),
        effective_units_before: 9_500,
        effective_units_after,
        reduction_apply_mode: zen_agent_domain::ReductionApplyMode::InPlaceMutate,
        reduction_outcome: "applied".to_owned(),
        reduction_stage: "microcompact".to_owned(),
        context_exhausted: false,
        compaction_disabled: false,
        replay_baseline_skipped: false,
        degraded_reason: None,
        recorded_at_unix_secs: index,
    }
}

#[test]
fn runtime_readiness_check_reports_ready_runtime_without_side_effects() -> anyhow::Result<()> {
    let snapshot =
        zen_agent_app::build_readiness_snapshot_for_test(zen_agent_app::ReadinessBuildInput {
            workspace_id: "default".to_owned(),
            session_id: None,
            checks: vec![zen_agent_app::build_managed_runtime_readiness_check_for_test(
                zen_agent_app::ManagedRuntimeReadinessInput {
                    runtime_count: 2,
                    ready_count: 1,
                    setup_needed_count: 1,
                    blocked_count: 0,
                    reason_codes: vec![
                        "runtime.ready".to_owned(),
                        "runtime.download_disabled".to_owned(),
                    ],
                    evidence_json: serde_json::json!({
                        "runtimes": [
                            {"runtime_kind":"node","state":"ready","source":"system_path","path_label":"system:node"},
                            {"runtime_kind":"python","state":"download_disabled","source":"unresolved","path_label":null}
                        ],
                        "side_effects":"none"
                    })
                    .to_string(),
                },
            )],
        })?;

    let check = &snapshot.checks[0];
    assert_eq!(check.check_id, "runtime.managed");
    assert_eq!(check.category, "diagnostics");
    assert_eq!(check.state, "warning");
    assert_eq!(check.reason_code, "readiness.runtime.setup_needed");
    assert_eq!(snapshot.side_effects, "none");
    assert!(check.evidence_json.contains("\"side_effects\":\"none\""));
    Ok(())
}

#[test]
fn runtime_readiness_check_blocks_invalid_manual_path_without_echoing_path() -> anyhow::Result<()> {
    let check = zen_agent_app::build_managed_runtime_readiness_check_for_test(
        zen_agent_app::ManagedRuntimeReadinessInput {
            runtime_count: 1,
            ready_count: 0,
            setup_needed_count: 0,
            blocked_count: 1,
            reason_codes: vec!["runtime.manual_path_invalid".to_owned()],
            evidence_json: serde_json::json!({
                "runtimes": [
                    {
                        "runtime_kind":"python",
                        "state":"path_invalid",
                        "source":"unresolved",
                        "path_label":"<redacted:absolute-path>"
                    }
                ],
                "side_effects":"none"
            })
            .to_string(),
        },
    );

    assert_eq!(check.state, "blocked");
    assert_eq!(check.reason_code, "readiness.runtime.blocked");
    assert!(!check.evidence_json.contains("C:\\Users"));
    assert!(!check.evidence_json.contains("/home/"));
    Ok(())
}

struct DiagnosticsSkillPackageFixture {
    root: std::path::PathBuf,
    profile_skills_dir: std::path::PathBuf,
    workspace_skills_dir: std::path::PathBuf,
}

impl DiagnosticsSkillPackageFixture {
    fn new(label: &str) -> Result<Self> {
        let root =
            std::env::temp_dir().join(format!("zen-agent-diagnostics-{label}-{}", Uuid::new_v4()));
        let profile_skills_dir = root.join(".zen-agent").join("skills");
        let workspace_skills_dir = root.join("skills");
        std::fs::create_dir_all(&profile_skills_dir)?;
        std::fs::create_dir_all(&workspace_skills_dir)?;
        Ok(Self {
            root,
            profile_skills_dir,
            workspace_skills_dir,
        })
    }

    fn write_skill(&self, dir_name: &str, skill_md: &str) -> Result<()> {
        let path = self.workspace_skills_dir.join(dir_name).join("SKILL.md");
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, skill_md)?;
        Ok(())
    }

    async fn build_service(&self) -> Result<zen_agent_app::ZenAgentApp> {
        let database_path = self.root.join("app.sqlite3");
        let database_url = format!(
            "sqlite://{}",
            database_path.to_string_lossy().replace('\\', "/")
        );
        let catalog = FilesystemSkillCatalog::new(
            self.profile_skills_dir.clone(),
            self.workspace_skills_dir.clone(),
        );
        Ok(zen_agent_app::RuntimeTestBuilder::sqlite()
            .with_database_url(database_url)
            .with_workspace_root(self.root.clone())
            .build_context_with_chat_model_and_extension_catalog(StubChatModel, catalog)
            .await?
            .app)
    }
}

async fn build_test_app_with_database_url_and_chat_model<M>(
    database_url: &str,
    chat_model: M,
) -> Result<zen_agent_app::ZenAgentApp>
where
    M: ChatModelPort + Clone + 'static,
{
    Ok(zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(database_url.to_owned())
        .build_with_chat_model(chat_model)
        .await?
        .app)
}

async fn build_test_app_with_database_url_workspace_root_and_chat_model<M>(
    database_url: &str,
    workspace_root: std::path::PathBuf,
    chat_model: M,
) -> Result<zen_agent_app::ZenAgentApp>
where
    M: ChatModelPort + Clone + 'static,
{
    Ok(zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(database_url.to_owned())
        .with_workspace_root(workspace_root)
        .build_with_chat_model(chat_model)
        .await?
        .app)
}
