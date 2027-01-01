use anyhow::Result;
use async_trait::async_trait;
use std::time::Duration;
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult,
    ContextFinalGuardEvaluatedPayload, ContextSignalEmittedPayload, ModelCallStartedPayload,
    ModelMessage, ModelReliabilityPolicy, NormalizedProviderError,
};
use zen_agent_ports::{
    ChatModelCapabilityMetadata, ChatModelPort, ModelAttemptContext, ModelRouteDescriptor,
};

#[derive(Clone)]
struct FallbackEvidenceModel;

#[derive(Clone)]
struct ProjectionFaultModel;

#[async_trait]
impl ChatModelPort for ProjectionFaultModel {
    async fn complete(&self, _request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant("projection fault is noninterfering"),
            },
        })
    }

    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        ChatModelCapabilityMetadata {
            provider: "p".repeat(zen_agent_domain::CONTEXT_EVIDENCE_IDENTIFIER_MAX_BYTES + 1),
            model: "projection-fault-model".to_owned(),
            streaming_state: "unsupported".to_owned(),
            streaming_unsupported_reason: Some("test".to_owned()),
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
            max_context_units: Some(8_000),
        }
    }
}

#[async_trait]
impl ChatModelPort for FallbackEvidenceModel {
    async fn complete(&self, _request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        unreachable!("attempt-aware completion is required")
    }

    async fn complete_attempt(
        &self,
        _request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
    ) -> Result<ChatCompletionResult> {
        if attempt.fallback_route_index.is_some() {
            return Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant("fallback evidence ok"),
                },
            });
        }
        Err(NormalizedProviderError::timeout("force fallback evidence").into())
    }

    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        ChatModelCapabilityMetadata {
            provider: "primary-evidence".to_owned(),
            model: "primary-evidence-model".to_owned(),
            streaming_state: "unsupported".to_owned(),
            streaming_unsupported_reason: Some("test".to_owned()),
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
            max_context_units: Some(8_000),
        }
    }

    fn effective_output_limit(
        &self,
        fallback: Option<usize>,
        requested: Option<u32>,
    ) -> Result<Option<u32>> {
        Ok(match fallback {
            None => requested,
            Some(_) => Some(requested.unwrap_or(1_024).min(1_024)),
        })
    }

    fn reliability_policy(&self) -> ModelReliabilityPolicy {
        ModelReliabilityPolicy {
            transient_recovery_enabled: true,
            max_attempts_per_provider: 1,
            max_total_attempts: 2,
            base_delay_ms: 0,
            max_delay_ms: 0,
            client_rebuild_after_failures: None,
            fallback_enabled: true,
        }
    }

    fn fallback_routes(&self) -> Vec<ModelRouteDescriptor> {
        vec![ModelRouteDescriptor::from_provider_status(
            "fallback-evidence-route",
            "fallback-evidence-provider",
            "fallback-evidence-model",
            true,
            false,
            None,
            Duration::from_secs(1),
            Duration::from_secs(1),
        )]
    }
}

#[tokio::test]
async fn runtime_events_dual_write_one_route_specific_v2_projection_per_attempt() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app_with_chat_model(FallbackEvidenceModel)
        .await?;
    let started = service.session().start_session().await?;
    let reply = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "typed evidence fallback prompt".to_owned(),
        )
        .await?;
    assert_eq!(reply.assistant_text, "fallback evidence ok");

    let events = service
        .session()
        .list_runtime_events_after(started.session_id, 0)
        .await?;
    let signal: ContextSignalEmittedPayload = serde_json::from_str(
        &events
            .iter()
            .find(|event| event.event_kind == "ContextSignalEmitted")
            .expect("context signal")
            .payload_json,
    )?;
    let signal_v2 = signal
        .context_control_evidence_v2
        .expect("context signal V2");
    assert_eq!(signal_v2.schema_revision, 2);
    assert_eq!(
        signal_v2
            .budget
            .expect("budget section")
            .final_guard_evaluation
            .as_deref(),
        Some("not_evaluated")
    );
    assert_eq!(
        signal_v2
            .calibration
            .expect("calibration section")
            .evaluation
            .as_deref(),
        Some("not_evaluated")
    );

    let starts = events
        .iter()
        .filter(|event| event.event_kind == "ModelCallStarted")
        .map(|event| serde_json::from_str::<ModelCallStartedPayload>(&event.payload_json))
        .collect::<Result<Vec<_>, _>>()?;
    let guards = events
        .iter()
        .filter(|event| event.event_kind == "ContextFinalGuardEvaluated")
        .map(|event| serde_json::from_str::<ContextFinalGuardEvaluatedPayload>(&event.payload_json))
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(starts.len(), 2);
    assert_eq!(guards.len(), 2);
    for (start, guard) in starts.iter().zip(&guards) {
        assert_eq!(start.provider, guard.provider);
        assert_eq!(start.model, guard.model);
        assert_eq!(
            serde_json::to_vec(&start.context_control_evidence_v2)?,
            serde_json::to_vec(&guard.context_control_evidence_v2)?,
        );
        let evidence = start
            .context_control_evidence_v2
            .as_ref()
            .expect("attempt V2");
        // The same reserve can be a conservative default or a known limit.
        let budget = serde_json::to_value(evidence.budget.as_ref().expect("budget section"))?;
        assert_eq!(budget["output_reserve_units"], 1_024);
        if start.is_fallback {
            assert_eq!(
                budget["degraded_reason"],
                "provider_window_missing_fallback"
            );
            assert_eq!(budget["output_reserve_source"], "effective_limit");
            assert_eq!(budget["output_limit_units"], 1_024);
        } else {
            assert!(budget["degraded_reason"].is_null());
            assert_eq!(budget["output_reserve_source"], "unknown_limit_default");
            assert!(budget.get("output_limit_units").is_none());
        }
        let calibration = evidence.calibration.as_ref().expect("calibration section");
        assert_eq!(calibration.evaluation.as_deref(), Some("evaluated"));
        assert_eq!(
            calibration.provider_id.as_deref(),
            Some(start.provider.as_str())
        );
        assert_eq!(calibration.model_id.as_deref(), Some(start.model.as_str()));
        assert_eq!(
            evidence
                .budget
                .as_ref()
                .expect("budget section")
                .provider_call_allowed,
            Some(guard.provider_call_allowed)
        );
        assert!(!start.global_planner_shadow_state.is_empty());
        assert!(guard.hard_input_limit_units > 0);
    }

    let fallback = starts.last().expect("fallback start");
    assert_eq!(fallback.provider, "fallback-evidence-provider");
    assert_eq!(fallback.model, "fallback-evidence-model");
    assert_ne!(
        starts[0].context_control_evidence_v2, fallback.context_control_evidence_v2,
        "primary and fallback projections must be route-specific"
    );
    Ok(())
}

#[tokio::test]
async fn projection_failure_keeps_flat_guard_decision_and_provider_behavior() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app_with_chat_model(ProjectionFaultModel)
        .await?;
    let started = service.session().start_session().await?;
    let reply = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "projection failure must not block provider".to_owned(),
        )
        .await?;
    assert_eq!(reply.assistant_text, "projection fault is noninterfering");

    let events = service
        .session()
        .list_runtime_events_after(started.session_id, 0)
        .await?;
    let model_start: ModelCallStartedPayload = serde_json::from_str(
        &events
            .iter()
            .find(|event| event.event_kind == "ModelCallStarted")
            .expect("model start")
            .payload_json,
    )?;
    let guard: ContextFinalGuardEvaluatedPayload = serde_json::from_str(
        &events
            .iter()
            .find(|event| event.event_kind == "ContextFinalGuardEvaluated")
            .expect("final guard")
            .payload_json,
    )?;
    assert!(model_start.context_control_evidence_v2.is_none());
    assert!(guard.context_control_evidence_v2.is_none());
    assert_eq!(
        model_start.context_evidence_projection_degraded_reason,
        Some(zen_agent_domain::EvidenceProjectionDegradedReason::ProjectionFailed)
    );
    assert_eq!(
        guard.context_evidence_projection_degraded_reason,
        model_start.context_evidence_projection_degraded_reason
    );
    assert!(guard.provider_call_allowed);
    assert_eq!(guard.reason, "within_hard_limit");
    Ok(())
}
