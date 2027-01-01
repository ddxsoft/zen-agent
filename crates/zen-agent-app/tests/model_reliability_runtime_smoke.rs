#[path = "support/retry_history.rs"]
mod retry_history;

use anyhow::Result;
use async_trait::async_trait;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult,
    ContextPlanningRolloutOverride, ContextReductionPolicy, ContextReductionPolicyOverride,
    EffectiveToolNamePolicy, FrontierRuntimeMode, ModelCallStartedPayload, ModelMessage,
    ModelReliabilityPolicy, ModelToolCall, NormalizedProviderError, ToolNameProjectionSnapshot,
};
use zen_agent_ports::{
    ChatModelCapabilityMetadata, ChatModelPort, ModelAttemptContext, ModelRouteDescriptor,
};

#[derive(Clone, Default)]
struct RetryScriptModel {
    withdraw_after_timeouts: bool,
    attempts: Arc<Mutex<Vec<ModelAttemptContext>>>,
    calls: Arc<Mutex<u32>>,
}

#[derive(Clone)]
struct PolicyScriptModel {
    attempts: Arc<Mutex<Vec<ModelAttemptContext>>>,
    calls: Arc<Mutex<u32>>,
    succeed_at: Option<u32>,
    error: NormalizedProviderError,
    policy: ModelReliabilityPolicy,
}

#[derive(Clone, Default)]
struct PostToolRetryModel {
    attempts: Arc<Mutex<Vec<ModelAttemptContext>>>,
    calls: Arc<Mutex<u32>>,
}

#[derive(Clone, Default)]
struct ShadowParityModel {
    requests: Arc<Mutex<Vec<ChatCompletionRequest>>>,
}

#[derive(Clone)]
struct FinalGuardRecordingModel {
    calls: Arc<Mutex<u32>>,
    max_context_units: Option<u32>,
}

#[derive(Clone)]
struct FinalGuardToolLoopModel {
    calls: Arc<Mutex<u32>>,
}

#[derive(Clone)]
struct ReactiveGuardModel {
    calls: Arc<Mutex<u32>>,
}

#[async_trait]
impl ChatModelPort for ReactiveGuardModel {
    async fn complete(&self, _request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        let mut calls = self.calls.lock().expect("calls lock");
        *calls += 1;
        if *calls == 1 {
            return Err(NormalizedProviderError::prompt_too_long("reactive fixture").into());
        }
        Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant("reactive retry guarded"),
            },
        })
    }

    fn supports_streaming(&self) -> bool {
        false
    }

    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        ChatModelCapabilityMetadata {
            provider: "reactive-guard".to_owned(),
            model: "reactive-guard".to_owned(),
            streaming_state: "unsupported".to_owned(),
            streaming_unsupported_reason: Some("test".to_owned()),
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
            max_context_units: Some(8_000),
        }
    }

    fn reliability_policy(&self) -> ModelReliabilityPolicy {
        ModelReliabilityPolicy {
            transient_recovery_enabled: true,
            max_attempts_per_provider: 2,
            max_total_attempts: 2,
            base_delay_ms: 0,
            max_delay_ms: 0,
            client_rebuild_after_failures: None,
            fallback_enabled: false,
        }
    }
}

#[async_trait]
impl ChatModelPort for FinalGuardToolLoopModel {
    async fn complete(&self, _request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        let mut calls = self.calls.lock().expect("calls lock");
        *calls += 1;
        Ok(if *calls == 1 {
            ChatCompletionResult {
                outcome: ChatCompletionOutcome::ToolCalls {
                    tool_calls: vec![ModelToolCall {
                        tool_call_id: "final-guard-tool-loop".to_owned(),
                        tool_name: "native.echo".to_owned(),
                        arguments_json: serde_json::json!({
                            "text": "FINAL_GUARD_TOOL_OUTPUT ".repeat(2_000)
                        })
                        .to_string(),
                    }],
                },
            }
        } else {
            ChatCompletionResult {
                outcome: ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant("must not reach second call"),
                },
            }
        })
    }

    fn supports_streaming(&self) -> bool {
        false
    }

    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        ChatModelCapabilityMetadata {
            provider: "final-guard-tool-loop".to_owned(),
            model: "final-guard-tool-loop".to_owned(),
            streaming_state: "unsupported".to_owned(),
            streaming_unsupported_reason: Some("test".to_owned()),
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
            max_context_units: Some(8_000),
        }
    }
}

#[async_trait]
impl ChatModelPort for FinalGuardRecordingModel {
    async fn complete(&self, _request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        *self.calls.lock().expect("calls lock") += 1;
        Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant("must not be called"),
            },
        })
    }

    fn supports_streaming(&self) -> bool {
        false
    }

    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        ChatModelCapabilityMetadata {
            provider: "final-guard-recording".to_owned(),
            model: "final-guard-recording".to_owned(),
            streaming_state: "unsupported".to_owned(),
            streaming_unsupported_reason: Some("test".to_owned()),
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
            max_context_units: self.max_context_units,
        }
    }
}

#[tokio::test]
async fn submit_prompt_final_guard_blocks_oversize_when_reduction_disabled() -> Result<()> {
    let calls = Arc::new(Mutex::new(0));
    let model = FinalGuardRecordingModel {
        calls: calls.clone(),
        max_context_units: Some(2_048),
    };
    let mut reduction = zen_agent_domain::ContextReductionPolicy::default();
    reduction.orchestrator_enabled = false;
    reduction.new_reduction_stages_enabled = false;
    reduction.global_context_planner_enabled = false;
    reduction.global_context_planner_shadow_enabled = false;
    reduction.composable_reduction_pipeline_enabled = false;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_context_reduction_policy(reduction)
        .build_app_with_chat_model(model)
        .await?;
    let started = service.session().start_session().await?;
    let sentinel = "FINAL_GUARD_RAW_PROMPT_SENTINEL ".repeat(2_000);
    assert!(service
        .session()
        .submit_prompt(started.session_id.clone(), sentinel.clone())
        .await
        .is_err());
    assert_eq!(*calls.lock().expect("calls lock"), 0);
    let events = service
        .session()
        .list_runtime_events_after(started.session_id, 0)
        .await?;
    let guard = events
        .iter()
        .find(|event| event.event_kind == "ContextFinalGuardEvaluated")
        .expect("final guard evidence");
    assert!(guard.payload_json.contains("final_hard_limit_exceeded"));
    let payload: zen_agent_domain::ContextFinalGuardEvaluatedPayload =
        serde_json::from_str(&guard.payload_json)?;
    assert!(!payload.provider_call_allowed);
    assert!(payload.hard_input_limit_units > 0);
    assert!(payload.estimated_input_units > payload.hard_input_limit_units);
    let evidence = payload
        .context_control_evidence_v2
        .expect("blocked request");
    let budget = evidence.budget.expect("measured budget");
    assert_eq!(budget.final_guard_evaluation.as_deref(), Some("evaluated"));
    assert_eq!(
        budget.hard_input_limit_units,
        Some(payload.hard_input_limit_units)
    );
    assert_eq!(
        evidence.reduction.unwrap().final_estimated_input_units,
        Some(payload.estimated_input_units)
    );
    assert!(!guard.payload_json.contains(&sentinel));
    assert!(!events
        .iter()
        .any(|event| event.event_kind == "ProviderErrorClassified"));
    Ok(())
}

#[tokio::test]
async fn envelope_invalid_records_guard_evidence_and_never_calls_provider() -> Result<()> {
    let calls = Arc::new(Mutex::new(0));
    let model = FinalGuardRecordingModel {
        calls: calls.clone(),
        max_context_units: Some(1),
    };
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_frontier_release_default(FrontierRuntimeMode::Legacy)
        .build_app_with_chat_model(model)
        .await?;
    let started = service.session().start_session().await?;
    assert!(service
        .session()
        .submit_prompt(started.session_id.clone(), "bounded prompt".to_owned())
        .await
        .is_err());
    assert_eq!(*calls.lock().expect("calls lock"), 0);
    let events = service
        .session()
        .list_runtime_events_after(started.session_id, 0)
        .await?;
    let guard = events
        .iter()
        .find(|event| event.event_kind == "ContextFinalGuardEvaluated")
        .expect("final guard evidence");
    assert!(guard.payload_json.contains("envelope_invalid"));
    let payload: zen_agent_domain::ContextFinalGuardEvaluatedPayload =
        serde_json::from_str(&guard.payload_json)?;
    let evidence = payload
        .context_control_evidence_v2
        .expect("invalid envelope");
    let budget = evidence.budget.unwrap();
    assert_eq!(
        budget.final_guard_evaluation.as_deref(),
        Some("not_evaluated")
    );
    assert_eq!(budget.hard_input_limit_units, None);
    assert_eq!(budget.effective_estimated_input_units, None);
    assert_eq!(
        evidence.reduction.unwrap().final_estimated_input_units,
        None
    );
    assert!(!payload.provider_call_allowed);
    assert!(!events
        .iter()
        .any(|event| event.event_kind == "ProviderErrorClassified"));
    Ok(())
}

#[tokio::test]
async fn planned_second_tool_loop_request_can_be_blocked_after_safe_first_request() -> Result<()> {
    let calls = Arc::new(Mutex::new(0));
    let model = FinalGuardToolLoopModel {
        calls: calls.clone(),
    };
    let mut reduction = zen_agent_domain::ContextReductionPolicy::default();
    reduction.orchestrator_enabled = false;
    reduction.new_reduction_stages_enabled = false;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_context_reduction_policy(reduction)
        .build_app_with_chat_model(model)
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
    assert!(service
        .session()
        .submit_prompt(started.session_id.clone(), "start tool loop".to_owned())
        .await
        .is_err());
    assert_eq!(*calls.lock().expect("calls lock"), 1);
    let events = service
        .session()
        .list_runtime_events_after(started.session_id, 0)
        .await?;
    let guard_events = events
        .iter()
        .filter(|event| event.event_kind == "ContextFinalGuardEvaluated")
        .collect::<Vec<_>>();
    assert_eq!(guard_events.len(), 2);
    let first: zen_agent_domain::ContextFinalGuardEvaluatedPayload =
        serde_json::from_str(&guard_events[0].payload_json)?;
    let second: zen_agent_domain::ContextFinalGuardEvaluatedPayload =
        serde_json::from_str(&guard_events[1].payload_json)?;
    assert!(first.provider_call_allowed);
    assert!(!second.provider_call_allowed);
    assert!(!second.attempt_id.is_empty());
    assert_ne!(first.attempt_id, second.attempt_id);
    // This is a protected live tool exchange. The tool must not be replayed.
    assert_eq!(second.reason, "final_hard_limit_exceeded");
    assert_eq!(
        events
            .iter()
            .filter(|event| event.event_kind == "ToolCallCompleted")
            .count(),
        1
    );
    assert!(events.iter().any(|event| {
        event.event_kind == "TaskStateChanged" && event.payload_json.contains("final_guard_blocked")
    }));
    assert!(!events
        .iter()
        .any(|event| event.event_kind == "ProviderErrorClassified"));
    Ok(())
}

#[tokio::test]
async fn retry_and_reactive_attempts_receive_distinct_guard_evidence() -> Result<()> {
    let calls = Arc::new(Mutex::new(0));
    let model = ReactiveGuardModel {
        calls: calls.clone(),
    };
    let (service, session_id) = retry_history::start(model).await?;
    let reply = service
        .session()
        .submit_prompt(session_id.clone(), "reactive guard prompt".to_owned())
        .await?;
    assert_eq!(reply.assistant_text, "reactive retry guarded");
    assert_eq!(*calls.lock().expect("calls lock"), 2);
    let events = service
        .session()
        .list_runtime_events_after(session_id, 0)
        .await?;
    let guards = events
        .iter()
        .filter(|event| event.event_kind == "ContextFinalGuardEvaluated")
        .collect::<Vec<_>>();
    assert_eq!(guards.len(), 2);
    assert!(guards.iter().all(|event| event
        .payload_json
        .contains(r#""provider_call_allowed":true"#)));
    assert_ne!(
        serde_json::from_str::<serde_json::Value>(&guards[0].payload_json)?["attempt_id"],
        serde_json::from_str::<serde_json::Value>(&guards[1].payload_json)?["attempt_id"]
    );
    Ok(())
}

#[async_trait]
impl ChatModelPort for ShadowParityModel {
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        let call_no = {
            let mut requests = self.requests.lock().expect("requests lock");
            requests.push(request);
            requests.len()
        };
        if call_no == 1 {
            return Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::ToolCalls {
                    tool_calls: vec![ModelToolCall {
                        tool_call_id: "shadow-parity-call".to_owned(),
                        tool_name: "native.echo".to_owned(),
                        arguments_json: serde_json::json!({ "text": "shadow parity tool" })
                            .to_string(),
                    }],
                },
            });
        }
        Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant("shadow parity"),
            },
        })
    }

    fn supports_streaming(&self) -> bool {
        false
    }

    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        ChatModelCapabilityMetadata {
            provider: "shadow-parity".to_owned(),
            model: "shadow-parity".to_owned(),
            streaming_state: "unsupported".to_owned(),
            streaming_unsupported_reason: Some("test".to_owned()),
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
            max_context_units: Some(8_000),
        }
    }
}

async fn capture_shadow_parity_requests(
    shadow_enabled: bool,
) -> Result<(Vec<ChatCompletionRequest>, Vec<ModelCallStartedPayload>)> {
    let model = ShadowParityModel::default();
    let requests = model.requests.clone();
    let mut policy = zen_agent_domain::ContextBudgetPolicy::legacy_default();
    policy.global_context_planner_shadow_enabled = shadow_enabled;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(std::env::temp_dir().join("zen-agent-m2-shadow-parity"))
        .with_context_budget_policy(policy)
        .with_context_reduction_policy(legacy_context_reduction_policy())
        .build_app_with_chat_model(model)
        .await?;
    let started = service.session().start_session().await?;
    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "shadow parity prompt".to_owned(),
        )
        .await?;
    let events = service
        .session()
        .list_runtime_events_after(started.session_id, 0)
        .await?;
    let started_payloads = events
        .iter()
        .filter(|event| event.event_kind == "ModelCallStarted")
        .map(|event| serde_json::from_str(&event.payload_json))
        .collect::<Result<Vec<_>, _>>()?;
    let captured = requests.lock().expect("requests lock").clone();
    Ok((captured, started_payloads))
}

#[tokio::test]
async fn shadow_on_off_preserves_guarded_legacy_request_bytes() -> Result<()> {
    let (shadow_off, shadow_off_events) = capture_shadow_parity_requests(false).await?;
    let (shadow_on, shadow_on_events) = capture_shadow_parity_requests(true).await?;

    assert_eq!(shadow_on, shadow_off);
    assert_eq!(shadow_on.len(), 2, "fixture must enter ToolLoop once");
    let first_request = &shadow_on[0];
    let tool_loop_request = &shadow_on[1];
    assert!(
        !first_request.tools.is_empty(),
        "fixture must exercise visible tools"
    );
    assert!(first_request.messages.iter().any(|message| {
        message
            .content
            .contains("Tool function names must match the provided tools list exactly")
    }));
    let tool_candidates =
        zen_agent_app::context_candidates_from_tools_for_test(&first_request.tools)?;
    let mut expected_tool_candidate_ids = first_request
        .tools
        .iter()
        .map(|tool| format!("tool-schema:{}", tool.name))
        .collect::<Vec<_>>();
    expected_tool_candidate_ids.sort();
    assert_eq!(
        tool_candidates
            .iter()
            .map(|candidate| candidate.id.as_str().to_owned())
            .collect::<Vec<_>>(),
        expected_tool_candidate_ids
    );
    let tool_loop_candidates =
        zen_agent_app::context_candidates_from_messages_for_test(&tool_loop_request.messages);
    assert!(tool_loop_candidates
        .iter()
        .any(|candidate| candidate.source == zen_agent_domain::ContextSourceKind::CurrentUser));
    assert!(tool_loop_candidates.iter().any(|candidate| {
        candidate.source == zen_agent_domain::ContextSourceKind::ActiveToolChain
            && candidate
                .id
                .as_str()
                .starts_with("message:active-tool-chain:")
    }));
    assert!(shadow_off_events
        .iter()
        .any(|payload| payload.global_planner_shadow_state == "disabled"));
    let enabled = shadow_on_events
        .iter()
        .find(|payload| payload.global_planner_shadow_state.starts_with("planned_"))
        .expect("enabled shadow attempt evidence");
    assert!(enabled.global_planner_shadow_reason.is_some());
    assert!(enabled.global_planner_candidate_count > 0);
    assert!(enabled.global_planner_decision_count > 0);
    assert!(enabled.global_planner_estimated_input_units.is_some());
    assert!(enabled.global_planner_rendered_input_units.is_some());
    let encoded = serde_json::to_string(enabled)?;
    assert!(!encoded.contains("shadow parity prompt"));
    assert!(!encoded.contains("shadow parity tool"));
    Ok(())
}

#[derive(Clone)]
struct FallbackScriptModel {
    attempts: Arc<Mutex<Vec<ModelAttemptContext>>>,
    limit_queries: Arc<Mutex<Vec<Option<usize>>>>,
    fallback_output_limit: Option<u32>,
    fallback_tool_capabilities: Vec<bool>,
    fallback_succeeds: bool,
    fallback_max_context_units: Option<u32>,
    compact_first: bool,
    tool_replay: Option<Arc<Mutex<Vec<ChatCompletionRequest>>>>,
}

impl FallbackScriptModel {
    fn new(fallback_supports_tools: bool) -> Self {
        Self {
            attempts: Arc::new(Mutex::new(Vec::new())),
            limit_queries: Default::default(),
            fallback_output_limit: None,
            fallback_tool_capabilities: vec![fallback_supports_tools],
            fallback_succeeds: true,
            fallback_max_context_units: None,
            compact_first: false,
            tool_replay: None,
        }
    }

    fn failing_fallback() -> Self {
        Self {
            fallback_succeeds: false,
            ..Self::new(true)
        }
    }
}

#[async_trait]
impl ChatModelPort for FallbackScriptModel {
    fn fallback_tool_name_policy(&self, _index: usize) -> EffectiveToolNamePolicy {
        if self.tool_replay.is_some() {
            EffectiveToolNamePolicy::ProviderSafeV1
        } else {
            self.tool_name_policy()
        }
    }

    fn effective_output_limit(
        &self,
        fallback: Option<usize>,
        requested: Option<u32>,
    ) -> Result<Option<u32>> {
        self.limit_queries.lock().unwrap().push(fallback);
        Ok(fallback.and(self.fallback_output_limit).or(requested))
    }

    async fn complete(&self, _request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        unreachable!("attempt-aware completion should be used")
    }

    async fn complete_attempt(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
    ) -> Result<ChatCompletionResult> {
        self.attempts
            .lock()
            .expect("attempts lock")
            .push(attempt.clone());
        if let Some(captured) = &self.tool_replay {
            let mut requests = captured.lock().expect("capture");
            requests.push(request);
            if requests.len() == 1 {
                return Ok(ChatCompletionResult {
                    outcome: ChatCompletionOutcome::ToolCalls {
                        tool_calls: vec![ModelToolCall {
                            tool_call_id: "echo-before-switch".into(),
                            tool_name: "native.echo".into(),
                            arguments_json: r#"{"text":"echo"}"#.into(),
                        }],
                    },
                });
            }
        }
        if self.compact_first && attempt.identity.attempt_no == 1 {
            return Err(NormalizedProviderError::prompt_too_long("primary overflow").into());
        }
        if attempt.fallback_route_index.is_some() && self.fallback_succeeds {
            return Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant("fallback-ok"),
                },
            });
        }
        Err(NormalizedProviderError::timeout("primary timeout").into())
    }

    fn supports_streaming(&self) -> bool {
        false
    }

    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        let mut metadata = RetryScriptModel::default().capability_metadata();
        if self.compact_first {
            metadata.max_context_units = Some(8_000);
        }
        metadata
    }

    fn reliability_policy(&self) -> ModelReliabilityPolicy {
        ModelReliabilityPolicy {
            transient_recovery_enabled: true,
            max_attempts_per_provider: if self.compact_first { 2 } else { 3 },
            max_total_attempts: 5,
            base_delay_ms: 0,
            max_delay_ms: 0,
            client_rebuild_after_failures: Some(2),
            fallback_enabled: true,
        }
    }

    fn fallback_routes(&self) -> Vec<ModelRouteDescriptor> {
        self.fallback_tool_capabilities
            .iter()
            .enumerate()
            .map(|(index, supports_tools)| {
                ModelRouteDescriptor::from_provider_status(
                    format!("fallback-{index}"),
                    "fallback-test",
                    format!("fallback-model-{index}"),
                    *supports_tools,
                    false,
                    self.fallback_max_context_units,
                    Duration::from_secs(1),
                    Duration::from_secs(1),
                )
            })
            .collect()
    }
}

#[async_trait]
impl ChatModelPort for PostToolRetryModel {
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        self.complete_script(request)
    }

    async fn complete_attempt(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
    ) -> Result<ChatCompletionResult> {
        self.attempts
            .lock()
            .expect("attempts lock")
            .push(attempt.clone());
        self.complete_script(request)
    }

    fn supports_streaming(&self) -> bool {
        false
    }

    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        RetryScriptModel::default().capability_metadata()
    }

    fn reliability_policy(&self) -> ModelReliabilityPolicy {
        RetryScriptModel::default().reliability_policy()
    }
}

impl PostToolRetryModel {
    fn complete_script(&self, _request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        let mut calls = self.calls.lock().expect("calls lock");
        *calls += 1;
        match *calls {
            1 => Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::ToolCalls {
                    tool_calls: vec![ModelToolCall {
                        tool_call_id: "post-tool-retry".to_owned(),
                        tool_name: "native.echo".to_owned(),
                        arguments_json: serde_json::json!({ "text": "tool-ok" }).to_string(),
                    }],
                },
            }),
            2 | 3 => Err(NormalizedProviderError::timeout("post-tool timeout").into()),
            _ => Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant("post-tool ok"),
                },
            }),
        }
    }
}

impl PolicyScriptModel {
    fn new(
        succeed_at: Option<u32>,
        error: NormalizedProviderError,
        policy: ModelReliabilityPolicy,
    ) -> Self {
        Self {
            attempts: Arc::new(Mutex::new(Vec::new())),
            calls: Arc::new(Mutex::new(0)),
            succeed_at,
            error,
            policy,
        }
    }

    fn next_result(&self) -> Result<ChatCompletionResult> {
        let mut calls = self.calls.lock().expect("calls lock");
        *calls += 1;
        if self.succeed_at == Some(*calls) {
            return Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant("ok"),
                },
            });
        }
        Err(self.error.clone().into())
    }
}

#[async_trait]
impl ChatModelPort for PolicyScriptModel {
    async fn complete(&self, _request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        self.next_result()
    }

    async fn complete_attempt(
        &self,
        _request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
    ) -> Result<ChatCompletionResult> {
        self.attempts
            .lock()
            .expect("attempts lock")
            .push(attempt.clone());
        self.next_result()
    }

    fn supports_streaming(&self) -> bool {
        false
    }

    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        RetryScriptModel::default().capability_metadata()
    }

    fn reliability_policy(&self) -> ModelReliabilityPolicy {
        self.policy.clone()
    }
}

impl RetryScriptModel {
    fn next_result(&self) -> Result<ChatCompletionResult> {
        let mut calls = self.calls.lock().expect("calls lock");
        *calls += 1;
        if *calls < 3 {
            return Err(NormalizedProviderError::timeout("scripted timeout").into());
        }
        Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant("ok"),
            },
        })
    }
}

#[async_trait]
impl ChatModelPort for RetryScriptModel {
    fn delegated_route_fingerprint(&self, _: Option<usize>) -> Result<Option<String>> {
        if self.withdraw_after_timeouts && *self.calls.lock().expect("calls lock") >= 2 {
            return Ok(Some("replacement".to_owned()));
        }
        Ok(self.withdraw_after_timeouts.then(|| "original".to_owned()))
    }

    async fn complete(&self, _request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        self.next_result()
    }

    async fn complete_attempt(
        &self,
        _request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
    ) -> Result<ChatCompletionResult> {
        self.attempts
            .lock()
            .expect("attempts lock")
            .push(attempt.clone());
        self.next_result()
    }

    fn supports_streaming(&self) -> bool {
        false
    }

    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        ChatModelCapabilityMetadata {
            provider: "retry-test".to_owned(),
            model: "retry-script".to_owned(),
            streaming_state: "unsupported".to_owned(),
            streaming_unsupported_reason: Some("test".to_owned()),
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
            max_context_units: None,
        }
    }

    fn reliability_policy(&self) -> ModelReliabilityPolicy {
        ModelReliabilityPolicy {
            transient_recovery_enabled: true,
            max_attempts_per_provider: 3,
            max_total_attempts: 3,
            base_delay_ms: 0,
            max_delay_ms: 0,
            client_rebuild_after_failures: Some(2),
            fallback_enabled: false,
        }
    }
}

#[tokio::test]
async fn rejected_rebuild_does_not_report_a_fresh_client() -> Result<()> {
    let model = RetryScriptModel {
        withdraw_after_timeouts: true,
        ..Default::default()
    };
    let calls = model.calls.clone();
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app_with_chat_model(model)
        .await?;
    let id = service.session().start_session().await?.session_id;
    assert!(service
        .session()
        .submit_prompt(id.clone(), "hello".to_owned())
        .await
        .is_err());
    assert_eq!(*calls.lock().expect("calls lock"), 2);
    let events = service.session().list_runtime_events_after(id, 0).await?;
    assert!(!events
        .iter()
        .any(|event| event.event_kind == "ProviderClientRebuilt"));
    Ok(())
}

#[tokio::test]
async fn retry_attempts_each_record_exactly_one_final_guard_decision() -> Result<()> {
    let model = RetryScriptModel::default();
    let attempts = model.attempts.clone();
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app_with_chat_model(model)
        .await?;
    let started = service.session().start_session().await?;
    let result = service
        .session()
        .submit_prompt(started.session_id.clone(), "hello".to_owned())
        .await?;
    assert_eq!(result.assistant_text, "ok");

    let observed = attempts.lock().expect("attempts lock").clone();
    assert_eq!(
        observed
            .iter()
            .map(|attempt| attempt.identity.attempt_no)
            .collect::<Vec<_>>(),
        vec![1, 2, 3]
    );
    assert_eq!(
        observed
            .iter()
            .map(|attempt| attempt.provider_generation)
            .collect::<Vec<_>>(),
        vec![0, 0, 1]
    );
    assert!(observed
        .windows(2)
        .all(|pair| pair[0].identity.model_call_id == pair[1].identity.model_call_id));

    let events = service
        .session()
        .list_runtime_events_after(started.session_id, 0)
        .await?;
    let reliability_kinds = events
        .iter()
        .map(|event| event.event_kind.as_str())
        .filter(|kind| {
            matches!(
                *kind,
                "ModelCallStarted"
                    | "ProviderErrorClassified"
                    | "ProviderClientRebuilt"
                    | "ModelRetryScheduled"
                    | "ModelCallCompleted"
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        reliability_kinds,
        vec![
            "ModelCallStarted",
            "ProviderErrorClassified",
            "ModelRetryScheduled",
            "ModelCallStarted",
            "ProviderErrorClassified",
            "ModelRetryScheduled",
            "ModelCallStarted",
            "ProviderClientRebuilt",
            "ModelCallCompleted",
        ]
    );
    let started_payloads = events
        .iter()
        .filter(|event| event.event_kind == "ModelCallStarted")
        .map(|event| serde_json::from_str::<ModelCallStartedPayload>(&event.payload_json))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    assert_eq!(
        started_payloads
            .iter()
            .map(|payload| payload.attempt_no)
            .collect::<Vec<_>>(),
        vec![1, 2, 3]
    );
    assert_eq!(
        started_payloads
            .iter()
            .map(|payload| payload.provider_generation)
            .collect::<Vec<_>>(),
        vec![0, 0, 1]
    );
    let guard_attempt_ids = events
        .iter()
        .filter(|event| event.event_kind == "ContextFinalGuardEvaluated")
        .map(|event| {
            Ok(
                serde_json::from_str::<serde_json::Value>(&event.payload_json)?["attempt_id"]
                    .as_str()
                    .expect("guard attempt id")
                    .to_owned(),
            )
        })
        .collect::<Result<Vec<_>>>()?;
    assert_eq!(guard_attempt_ids.len(), started_payloads.len());
    for started in &started_payloads {
        assert_eq!(
            guard_attempt_ids
                .iter()
                .filter(|attempt_id| *attempt_id == &started.attempt_id)
                .count(),
            1,
            "each attempt must own exactly one final guard decision"
        );
    }
    Ok(())
}

fn legacy_context_reduction_policy() -> ContextReductionPolicy {
    ContextReductionPolicy {
        global_context_planner_enabled: false,
        global_context_planner_shadow_enabled: false,
        composable_reduction_pipeline_enabled: false,
        ..ContextReductionPolicy::default()
    }
}

#[tokio::test]
async fn retry_disabled_stops_after_the_first_attempt() -> Result<()> {
    let policy = ModelReliabilityPolicy {
        transient_recovery_enabled: false,
        max_attempts_per_provider: 3,
        max_total_attempts: 3,
        base_delay_ms: 0,
        max_delay_ms: 0,
        client_rebuild_after_failures: Some(2),
        fallback_enabled: false,
    };
    let model = PolicyScriptModel::new(
        None,
        NormalizedProviderError::timeout("scripted timeout"),
        policy,
    );
    let attempts = model.attempts.clone();
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app_with_chat_model(model)
        .await?;
    let started = service.session().start_session().await?;
    service
        .session()
        .submit_prompt(started.session_id.clone(), "hello".to_owned())
        .await
        .expect_err("disabled recovery must preserve fail-fast behavior");
    assert_eq!(attempts.lock().expect("attempts lock").len(), 1);
    let events = service
        .session()
        .list_runtime_events_after(started.session_id, 0)
        .await?;
    assert!(!events
        .iter()
        .any(|event| event.event_kind == "ModelRetryScheduled"));
    Ok(())
}

#[tokio::test]
async fn retry_after_is_clamped_by_the_policy_max_delay() -> Result<()> {
    let policy = ModelReliabilityPolicy {
        transient_recovery_enabled: true,
        max_attempts_per_provider: 2,
        max_total_attempts: 2,
        base_delay_ms: 1,
        max_delay_ms: 7,
        client_rebuild_after_failures: None,
        fallback_enabled: false,
    };
    let model = PolicyScriptModel::new(
        Some(2),
        NormalizedProviderError::http_status(503, Some(999)),
        policy,
    );
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app_with_chat_model(model)
        .await?;
    let started = service.session().start_session().await?;
    let result = service
        .session()
        .submit_prompt(started.session_id.clone(), "hello".to_owned())
        .await?;
    assert_eq!(result.assistant_text, "ok");
    let events = service
        .session()
        .list_runtime_events_after(started.session_id, 0)
        .await?;
    let retry = events
        .iter()
        .find(|event| event.event_kind == "ModelRetryScheduled")
        .expect("retry event");
    let payload: zen_agent_domain::ModelRetryScheduledPayload =
        serde_json::from_str(&retry.payload_json)?;
    assert_eq!(payload.delay_ms, 7);
    Ok(())
}

#[tokio::test]
async fn retry_exhaustion_stops_at_the_total_attempt_budget() -> Result<()> {
    let policy = ModelReliabilityPolicy {
        transient_recovery_enabled: true,
        max_attempts_per_provider: 3,
        max_total_attempts: 3,
        base_delay_ms: 0,
        max_delay_ms: 0,
        client_rebuild_after_failures: None,
        fallback_enabled: false,
    };
    let model = PolicyScriptModel::new(
        None,
        NormalizedProviderError::timeout("scripted timeout"),
        policy,
    );
    let attempts = model.attempts.clone();
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app_with_chat_model(model)
        .await?;
    let started = service.session().start_session().await?;
    service
        .session()
        .submit_prompt(started.session_id, "hello".to_owned())
        .await
        .expect_err("exhausted retries must fail");
    assert_eq!(attempts.lock().expect("attempts lock").len(), 3);
    Ok(())
}

#[tokio::test]
async fn terminal_retry_exhaustion_emits_one_failed_event_before_task_state() -> Result<()> {
    let policy = ModelReliabilityPolicy {
        transient_recovery_enabled: true,
        max_attempts_per_provider: 2,
        max_total_attempts: 2,
        base_delay_ms: 0,
        max_delay_ms: 0,
        client_rebuild_after_failures: None,
        fallback_enabled: false,
    };
    let model = PolicyScriptModel::new(
        None,
        NormalizedProviderError::timeout("scripted timeout"),
        policy,
    );
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app_with_chat_model(model)
        .await?;
    let started = service.session().start_session().await?;
    service
        .session()
        .submit_prompt(started.session_id.clone(), "hello".to_owned())
        .await
        .expect_err("exhausted retries must fail");
    let events = service
        .session()
        .list_runtime_events_after(started.session_id, 0)
        .await?;
    let terminal = events
        .iter()
        .filter(|event| {
            matches!(
                event.event_kind.as_str(),
                "AssistantTurnCompleted"
                    | "AssistantTurnInterrupted"
                    | "AssistantTurnFailed"
                    | "TurnCancelled"
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(terminal.len(), 1);
    assert_eq!(terminal[0].event_kind, "AssistantTurnFailed");
    let terminal_index = events
        .iter()
        .position(|event| event.event_kind == "AssistantTurnFailed")
        .expect("failed terminal event");
    assert_eq!(events[terminal_index + 1].event_kind, "TaskStateChanged");
    Ok(())
}

#[tokio::test]
async fn retry_sequence_is_identical_after_a_successful_tool_result() -> Result<()> {
    let model = PostToolRetryModel::default();
    let attempts = model.attempts.clone();
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app_with_chat_model(model)
        .await?;
    let started = service.session().start_session().await?;
    let result = service
        .session()
        .submit_prompt(started.session_id, "echo then answer".to_owned())
        .await?;
    assert_eq!(result.assistant_text, "post-tool ok");
    let observed = attempts.lock().expect("attempts lock").clone();
    assert_eq!(observed.len(), 4);
    assert_eq!(observed[0].identity.attempt_no, 1);
    assert_eq!(
        observed[1..]
            .iter()
            .map(|attempt| attempt.identity.attempt_no)
            .collect::<Vec<_>>(),
        vec![1, 2, 3]
    );
    assert_eq!(
        observed[1..]
            .iter()
            .map(|attempt| attempt.provider_generation)
            .collect::<Vec<_>>(),
        vec![0, 0, 1]
    );
    assert_ne!(
        observed[0].identity.model_call_id,
        observed[1].identity.model_call_id
    );
    assert!(observed[1..]
        .windows(2)
        .all(|pair| pair[0].identity.model_call_id == pair[1].identity.model_call_id));
    Ok(())
}

#[tokio::test]
async fn compacted_fallback_reprojects_only_retained_tools_and_history() -> Result<()> {
    let mut model = FallbackScriptModel::new(true);
    let captured = Arc::new(Mutex::new(Vec::new()));
    model.tool_replay = Some(captured.clone());
    model.compact_first = true;
    model.fallback_max_context_units = Some(10_000);
    let (service, id) = retry_history::start(model).await?;
    let answer = service
        .session()
        .submit_prompt(id.clone(), "echo then answer".into())
        .await?;
    assert_eq!(answer.assistant_text, "fallback-ok");
    let events = service.session().list_runtime_events_after(id, 0).await?;
    assert_eq!(
        events
            .iter()
            .filter(|event| event.event_kind == "ToolCallCompleted")
            .count(),
        1
    );

    let requests = captured.lock().expect("captured requests");
    assert_eq!(requests.len(), 4);
    let (reduced, fallback) = (&requests[2], &requests[3]);
    assert!(reduced.messages.len() < requests[1].messages.len());
    let names = reduced
        .tools
        .iter()
        .map(|tool| tool.name.clone())
        .collect::<Vec<_>>();
    let projection =
        ToolNameProjectionSnapshot::build(EffectiveToolNamePolicy::ProviderSafeV1, &names)?;
    let wire = projection.wire_for_canonical("native.echo").expect("echo");
    assert_ne!(wire, "native.echo");
    assert_eq!(
        fallback
            .tools
            .iter()
            .map(|tool| tool.name.clone())
            .collect::<Vec<_>>(),
        projection.callable_wire_names()
    );
    assert!(fallback
        .tools
        .iter()
        .all(|tool| tool.description.contains(&format!("`{}`", tool.name))));
    let mut expected = reduced.messages.clone();
    for message in &mut expected {
        for call in &mut message.tool_calls {
            call.tool_name = projection.wire_for_history(&call.tool_name);
        }
        if let Some(name) = &mut message.tool_name {
            *name = projection.wire_for_history(name);
        }
    }
    assert!(expected.iter().any(|message| {
        message
            .tool_calls
            .iter()
            .any(|call| call.tool_call_id == "echo-before-switch" && call.tool_name == wire)
    }));
    assert!(expected
        .iter()
        .any(|message| message.tool_call_id.as_deref() == Some("echo-before-switch")));
    assert!(fallback.messages == expected);
    let guard = events
        .iter()
        .rev()
        .find(|event| event.event_kind == "ContextFinalGuardEvaluated")
        .expect("final attempt guard");
    let guard: zen_agent_domain::ContextFinalGuardEvaluatedPayload =
        serde_json::from_str(&guard.payload_json)?;
    assert_eq!(guard.model, "fallback-model-0");
    // The primary's 8,000-unit window is not a workspace limit.
    assert_eq!(guard.hard_input_limit_units, 8_078);
    assert_eq!(
        guard.estimated_input_units,
        zen_agent_app::estimate_request_units_for_test(fallback, 128).total_input_units
    );
    Ok(())
}

#[tokio::test]
async fn invalid_fallback_after_compacted_retry_records_guard_and_fails_task() -> Result<()> {
    let mut model = FallbackScriptModel::new(true);
    model.compact_first = true;
    model.fallback_max_context_units = Some(8_000);
    model.fallback_output_limit = Some(8_000);
    let attempts = model.attempts.clone();
    let (service, id) = retry_history::start(model).await?;
    service
        .session()
        .submit_prompt(id.clone(), "continue".to_owned())
        .await
        .expect_err("fallback has no input capacity");
    assert_eq!(attempts.lock().expect("attempts lock").len(), 2);
    let events = service.session().list_runtime_events_after(id, 0).await?;
    assert!(events.iter().any(|event| {
        event.event_kind == "ReactiveRetryAttemptRecorded"
            && event.payload_json.contains(r#""result_state":"failed""#)
    }));
    assert!(events.iter().any(|event| {
        event.event_kind == "ContextFinalGuardEvaluated"
            && event.payload_json.contains("fallback-model-0")
            && event.payload_json.contains("envelope_invalid")
            && event
                .payload_json
                .contains(r#""provider_call_allowed":false"#)
    }));
    assert!(events.iter().any(|event| {
        event.event_kind == "TaskStateChanged"
            && event.payload_json.contains(r#""to_state":"FAILED""#)
            && event.payload_json.contains("envelope_invalid")
    }));
    Ok(())
}

#[tokio::test]
async fn final_guard_recomputes_for_smaller_fallback_route() -> Result<()> {
    let mut model = FallbackScriptModel::new(true);
    model.fallback_max_context_units = Some(1_200);
    let attempts = model.attempts.clone();
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_context_reduction_policy(legacy_context_reduction_policy())
        .build_app_with_chat_model(model)
        .await?;
    let started = service.session().start_session().await?;
    assert!(service
        .session()
        .submit_prompt(started.session_id.clone(), "hello".to_owned())
        .await
        .is_err());
    let observed = attempts.lock().expect("attempts lock").clone();
    assert_eq!(observed.len(), 3, "fallback provider must not be called");
    assert!(observed
        .iter()
        .all(|attempt| attempt.fallback_route_index.is_none()));
    let events = service
        .session()
        .list_runtime_events_after(started.session_id, 0)
        .await?;
    assert!(events.iter().any(|event| {
        event.event_kind == "ContextFinalGuardEvaluated"
            && event.payload_json.contains("fallback-model-0")
            && event
                .payload_json
                .contains(r#""provider_call_allowed":false"#)
    }));
    Ok(())
}

#[tokio::test]
async fn fallback_route_rebuilds_envelope_plan_estimate_and_guard() -> Result<()> {
    let mut model = FallbackScriptModel::new(true);
    model.fallback_max_context_units = Some(1_200);
    let attempts = model.attempts.clone();
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app_with_chat_model(model)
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

    let error = service
        .session()
        .submit_prompt(started.session_id.clone(), "planned fallback".to_owned())
        .await
        .expect_err("smaller fallback must be rejected locally");
    assert!(error.to_string().contains("critical_input_exceeds_budget"));
    assert_eq!(attempts.lock().expect("attempts lock").len(), 3);

    let events = service
        .session()
        .list_runtime_events_after(started.session_id, 0)
        .await?;
    assert!(events.iter().any(|event| {
        event.event_kind == "TaskStateChanged"
            && event.payload_json.contains("critical_input_exceeds_budget")
    }));
    assert!(!events
        .iter()
        .any(|event| event.event_kind == "ProviderErrorClassified"
            && event.payload_json.contains("fallback-model-0")));
    Ok(())
}

#[tokio::test]
async fn fallback_selects_a_request_scoped_route_without_mutating_primary_metadata() -> Result<()> {
    let mut model = FallbackScriptModel::new(true);
    model.fallback_max_context_units = Some(8_000);
    model.fallback_output_limit = Some(2_048);
    let attempts = model.attempts.clone();
    let primary_before = model.capability_metadata();
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app_with_chat_model(model.clone())
        .await?;
    let started = service.session().start_session().await?;
    let result = service
        .session()
        .submit_prompt(started.session_id.clone(), "hello".to_owned())
        .await?;
    assert_eq!(result.assistant_text, "fallback-ok");
    assert_eq!(model.capability_metadata(), primary_before);
    let observed = attempts.lock().expect("attempts lock").clone();
    assert_eq!(observed.len(), 4);
    assert_eq!(observed[3].fallback_route_index, Some(0));
    assert_eq!(observed[3].route.route_id, "fallback-0");
    // Plan once, then confirm the same route after admission on every send.
    let queries = [None, None, None, Some(0)].map(|route| [route, route]);
    assert_eq!(*model.limit_queries.lock().unwrap(), queries.as_flattened());
    let events = service
        .session()
        .list_runtime_events_after(started.session_id, 0)
        .await?;
    let selected = events
        .iter()
        .filter(|event| event.event_kind == "ModelFallbackSelected")
        .collect::<Vec<_>>();
    assert_eq!(selected.len(), 1);
    assert!(selected[0].payload_json.contains("fallback-0"));
    let guard = events
        .iter()
        .rev()
        .find(|event| event.event_kind == "ContextFinalGuardEvaluated")
        .expect("fallback guard");
    let guard: zen_agent_domain::ContextFinalGuardEvaluatedPayload =
        serde_json::from_str(&guard.payload_json)?;
    assert_eq!(guard.hard_input_limit_units, 5_228);
    Ok(())
}

#[tokio::test]
async fn fallback_skips_a_route_that_cannot_serve_visible_tools() -> Result<()> {
    let model = FallbackScriptModel::new(false);
    let attempts = model.attempts.clone();
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app_with_chat_model(model)
        .await?;
    let started = service.session().start_session().await?;
    service
        .session()
        .submit_prompt(started.session_id, "hello".to_owned())
        .await
        .expect_err("incompatible fallback must not run");
    assert_eq!(attempts.lock().expect("attempts lock").len(), 3);
    Ok(())
}

#[tokio::test]
async fn fallback_skips_an_incompatible_route_and_selects_the_next_compatible_route() -> Result<()>
{
    let mut model = FallbackScriptModel::new(false);
    model.fallback_tool_capabilities.push(true);
    let attempts = model.attempts.clone();
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app_with_chat_model(model)
        .await?;
    let started = service.session().start_session().await?;
    let result = service
        .session()
        .submit_prompt(started.session_id.clone(), "hello".to_owned())
        .await?;
    assert_eq!(result.assistant_text, "fallback-ok");
    let observed = attempts.lock().expect("attempts lock").clone();
    assert_eq!(observed.len(), 4);
    assert_eq!(observed[3].fallback_route_index, Some(1));
    assert_eq!(observed[3].route.route_id, "fallback-1");
    Ok(())
}

#[tokio::test]
async fn failing_fallback_stops_after_two_route_attempts_at_the_five_attempt_total_ceiling(
) -> Result<()> {
    let model = FallbackScriptModel::failing_fallback();
    let attempts = model.attempts.clone();
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app_with_chat_model(model)
        .await?;
    let started = service.session().start_session().await?;
    service
        .session()
        .submit_prompt(started.session_id.clone(), "hello".to_owned())
        .await
        .expect_err("total attempt budget must terminate a failing fallback");
    let observed = attempts.lock().expect("attempts lock").clone();
    assert_eq!(observed.len(), 5);
    assert_eq!(
        observed
            .iter()
            .filter(|attempt| attempt.fallback_route_index == Some(0))
            .count(),
        2
    );
    let events = service
        .session()
        .list_runtime_events_after(started.session_id, 0)
        .await?;
    assert_eq!(
        events
            .iter()
            .filter(|event| event.event_kind == "ModelFallbackSelected")
            .count(),
        1
    );
    Ok(())
}
