use anyhow::Result;
use async_trait::async_trait;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, ModelCallStartedPayload,
    ModelMessage, ModelReliabilityPolicy, ModelToolCall, NormalizedProviderError,
};
use zen_agent_ports::{
    ChatModelCapabilityMetadata, ChatModelPort, ModelAttemptContext, ModelRouteDescriptor,
};

#[derive(Clone, Default)]
struct RetryScriptModel {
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
async fn global_planner_shadow_keeps_legacy_request_byte_for_byte() -> Result<()> {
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
    fallback_tool_capabilities: Vec<bool>,
    fallback_succeeds: bool,
}

impl FallbackScriptModel {
    fn new(fallback_supports_tools: bool) -> Self {
        Self {
            attempts: Arc::new(Mutex::new(Vec::new())),
            fallback_tool_capabilities: vec![fallback_supports_tools],
            fallback_succeeds: true,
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
    async fn complete(&self, _request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        unreachable!("attempt-aware completion should be used")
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
        RetryScriptModel::default().capability_metadata()
    }

    fn reliability_policy(&self) -> ModelReliabilityPolicy {
        ModelReliabilityPolicy {
            transient_recovery_enabled: true,
            max_attempts_per_provider: 3,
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
                    None,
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
async fn retry_rebuild_sequence_uses_one_logical_model_call() -> Result<()> {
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
            "ProviderClientRebuilt",
            "ModelRetryScheduled",
            "ModelCallStarted",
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
    Ok(())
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
async fn fallback_selects_a_request_scoped_route_without_mutating_primary_metadata() -> Result<()> {
    let model = FallbackScriptModel::new(true);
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
