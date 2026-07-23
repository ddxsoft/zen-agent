use anyhow::Result;
use async_trait::async_trait;
use std::sync::{Arc, Mutex};
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, ModelCallStartedPayload,
    ModelMessage, ModelReliabilityPolicy, ModelToolCall, NormalizedProviderError,
};
use zen_agent_ports::{ChatModelCapabilityMetadata, ChatModelPort, ModelAttemptContext};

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
