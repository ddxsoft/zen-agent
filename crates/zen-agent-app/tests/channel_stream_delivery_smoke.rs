use anyhow::Result;
use async_trait::async_trait;
use std::sync::{Arc, Mutex};
use time::{Duration, OffsetDateTime};
use tokio_stream::wrappers::ReceiverStream;
use uuid::Uuid;
use zen_agent_app::{
    ChannelBindingReviewRequest, ChannelIngressRequest, ChannelStreamSupervisorConfig,
    ChannelStreamSupervisorInput, RuntimeBuilder, RuntimeTestBuilder,
};
use zen_agent_domain::{
    AssistantDeltaPayload, AssistantTurnCompletedPayload, AssistantTurnFailedPayload,
    AssistantTurnInterruptedPayload, ChannelDeliveryGovernancePolicy,
    ChannelPromptEvidenceRecordedPayload, ChatCompletionOutcome, ChatCompletionRequest,
    ChatCompletionResult, ChatModelStreamEvent, FeishuCallbackEventMode,
    FeishuChannelCheckEvidence, FeishuChannelConfig, FeishuChannelConfigId,
    FeishuChannelReadinessState, FeishuChannelReasonCode, ModelMessage, RuntimeEventId,
    RuntimeEventKind, RuntimeEventRecord, SessionId, TaskId,
};
use zen_agent_ports::{
    ChannelDeliveryGovernanceStatePort, ChannelStorePort, ChannelStreamAbandonRequest,
    ChannelStreamDeliveryPort, ChannelStreamDraftRequest, ChannelStreamDraftResult,
    ChannelStreamFinalizeRequest, ChannelStreamUpdateRequest, ChatModelCapabilityMetadata,
    ChatModelPort, ChatModelStream, DraftHandle, CHANNEL_STREAM_DELIVERY_REDACTION_MARKER,
};

#[tokio::test]
async fn governance_body_expansion_blocks_stream_adapter_mutations() -> Result<()> {
    let name = "stream-governance-expansion";
    let database_url = temp_sqlite_database_url(name);
    let stream = Arc::new(ScriptedStreamDelivery::default());
    let registry = zen_agent_channel_composition::ChannelTransportRegistry::default()
        .with_feishu_stream_for_test(stream.clone());
    let service = RuntimeTestBuilder::sqlite()
        .with_database_url(database_url.clone())
        .with_channel_transport_registry(Arc::new(registry))
        .build_app()
        .await?;
    let fixture =
        finish_feishu_stream_fixture_setup(name, true, stream.clone(), service, None).await?;
    let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&database_url).await?;
    let channel = store
        .get_channel_by_adapter_id("feishu.default")
        .await?
        .expect("feishu channel");
    store
        .record_feishu_channel_check_evidence(FeishuChannelCheckEvidence {
            evidence_id: Uuid::new_v4().to_string(),
            adapter_id: "feishu.default".to_owned(),
            state: FeishuChannelReadinessState::Ready,
            reason_code: FeishuChannelReasonCode::ConfigReady,
            transport: "http".to_owned(),
            endpoint_host_summary: "open.feishu.cn".to_owned(),
            credential_ref_summary: vec!["app secret ref:present".to_owned()],
            trust_posture: "trusted".to_owned(),
            network_egress_posture: "allowed".to_owned(),
            redaction_marker: "secret_redacted".to_owned(),
            message: None,
            checked_at: OffsetDateTime::now_utc(),
        })
        .await?;
    store
        .upsert_channel_delivery_governance_policy(
            &channel.channel_id,
            ChannelDeliveryGovernancePolicy {
                enforcement_enabled: true,
                rate_window_seconds: 60,
                rate_max_messages: 10,
                rate_max_body_bytes: 1,
                quota_window_seconds: 3_600,
                quota_max_messages: 100,
                quota_max_body_bytes: 10_000,
            },
            OffsetDateTime::now_utc(),
        )
        .await?;
    let task_id = TaskId(Uuid::new_v4());
    let session_id = SessionId(Uuid::new_v4());
    let outcome = fixture
        .service
        .channel()
        .run_channel_stream_supervisor(ChannelStreamSupervisorInput {
            task_id: task_id.clone(),
            session_id: session_id.clone(),
            evidence: fixture.channel_prompt_evidence(&task_id, "governance-expansion"),
            events: vec![
                assistant_delta_event(session_id.clone(), 1, task_id.clone(), "blocked", false),
                assistant_completed_event(session_id, 2, "blocked"),
            ],
            final_assistant_text: "blocked".to_owned(),
            config: supervisor_config(true, 1),
        })
        .await?;

    assert!(stream.recorded_calls().is_empty());
    assert_eq!(outcome.terminal_state, "governance_retry");
    assert!(outcome.delivery.is_some());
    let attempts = fixture
        .service
        .channel()
        .list_channel_delivery_attempts(10)
        .await?;
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].state, "RETRY_SCHEDULED");
    assert_eq!(attempts[0].governance_decision.as_deref(), Some("RETRY"));
    Ok(())
}
struct ScriptedStreamDelivery {
    calls: Mutex<Vec<String>>,
    fail_update_after: Mutex<Option<usize>>,
    fail_finalize: Mutex<bool>,
    provider_draft_id: Mutex<String>,
}

impl ScriptedStreamDelivery {
    fn recorded_calls(&self) -> Vec<String> {
        self.calls.lock().expect("calls mutex").clone()
    }

    fn set_fail_update_after(&self, threshold: Option<usize>) {
        *self
            .fail_update_after
            .lock()
            .expect("fail_update_after mutex") = threshold;
    }

    fn set_provider_draft_id(&self, provider_draft_id: &str) {
        *self
            .provider_draft_id
            .lock()
            .expect("provider_draft_id mutex") = provider_draft_id.to_owned();
    }
}

impl Default for ScriptedStreamDelivery {
    fn default() -> Self {
        Self {
            calls: Mutex::new(Vec::new()),
            fail_update_after: Mutex::new(None),
            fail_finalize: Mutex::new(false),
            provider_draft_id: Mutex::new("om-provider-draft-secret-value".to_owned()),
        }
    }
}

#[async_trait]
impl ChannelStreamDeliveryPort for ScriptedStreamDelivery {
    async fn send_draft(
        &self,
        request: ChannelStreamDraftRequest,
    ) -> Result<ChannelStreamDraftResult> {
        self.calls
            .lock()
            .expect("calls mutex")
            .push(format!("send:{}", request.text));
        Ok(ChannelStreamDraftResult {
            adapter_id: request.adapter_id.clone(),
            handle: DraftHandle::new(
                request.adapter_id,
                request.thread_binding_id,
                request.external_thread_id,
                self.provider_draft_id
                    .lock()
                    .expect("provider_draft_id mutex")
                    .clone(),
            ),
            provider_message_id_summary: Some("om:***raft".to_owned()),
            adapter_payload_hash: "sha256:draft".to_owned(),
            redaction_marker: CHANNEL_STREAM_DELIVERY_REDACTION_MARKER.to_owned(),
            message: None,
        })
    }

    async fn update_draft(&self, request: ChannelStreamUpdateRequest) -> Result<()> {
        let mut calls = self.calls.lock().expect("calls mutex");
        calls.push(format!("update:{}", request.text));
        if self
            .fail_update_after
            .lock()
            .expect("fail_update_after mutex")
            .is_some_and(|threshold| {
                calls
                    .iter()
                    .filter(|call| call.starts_with("update:"))
                    .count()
                    >= threshold
            })
        {
            anyhow::bail!("channel.stream.update_failed");
        }
        Ok(())
    }

    async fn finalize_draft(&self, request: ChannelStreamFinalizeRequest) -> Result<()> {
        self.calls
            .lock()
            .expect("calls mutex")
            .push(format!("finalize:{}", request.text));
        if *self.fail_finalize.lock().expect("fail_finalize mutex") {
            anyhow::bail!("channel.stream.finalize_failed");
        }
        Ok(())
    }

    async fn abandon_draft(&self, _request: ChannelStreamAbandonRequest) -> Result<()> {
        self.calls
            .lock()
            .expect("calls mutex")
            .push("abandon".to_owned());
        Ok(())
    }
}

#[derive(Clone)]
struct PlannedStreamingChatModel;

#[async_trait]
impl ChatModelPort for PlannedStreamingChatModel {
    async fn complete(&self, _request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant("complete fallback should not run"),
            },
        })
    }

    async fn stream(&self, _request: ChatCompletionRequest) -> Result<ChatModelStream> {
        Ok(Box::pin(tokio_stream::iter(vec![
            Ok(ChatModelStreamEvent::MessageStarted),
            Ok(ChatModelStreamEvent::AssistantTextDelta {
                delta: "hook ".to_owned(),
            }),
            Ok(ChatModelStreamEvent::AssistantTextDelta {
                delta: "streamed".to_owned(),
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
            provider: "stream-hook-test".to_owned(),
            model: "stream-hook-model".to_owned(),
            streaming_state: "supported".to_owned(),
            streaming_unsupported_reason: None,
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
            max_context_units: None,
        }
    }
}

#[derive(Clone)]
struct FailingStreamingChatModel;

#[async_trait]
impl ChatModelPort for FailingStreamingChatModel {
    async fn complete(&self, _request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        unreachable!("streaming path should be used")
    }

    async fn stream(&self, _request: ChatCompletionRequest) -> Result<ChatModelStream> {
        Ok(Box::pin(tokio_stream::iter(vec![
            Ok(ChatModelStreamEvent::MessageStarted),
            Ok(ChatModelStreamEvent::AssistantTextDelta {
                delta: "partial".to_owned(),
            }),
            Err(anyhow::anyhow!("stream reset after partial output")),
        ])))
    }

    fn supports_streaming(&self) -> bool {
        true
    }

    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        PlannedStreamingChatModel.capability_metadata()
    }
}

#[derive(Clone)]
struct GatedStreamingChatModel {
    stream: Arc<ScriptedStreamDelivery>,
}

#[async_trait]
impl ChatModelPort for GatedStreamingChatModel {
    async fn complete(&self, _request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant("complete fallback should not run"),
            },
        })
    }

    async fn stream(&self, _request: ChatCompletionRequest) -> Result<ChatModelStream> {
        let stream_delivery = self.stream.clone();
        let (tx, rx) = tokio::sync::mpsc::channel(8);
        tokio::spawn(async move {
            let _ = tx.send(Ok(ChatModelStreamEvent::MessageStarted)).await;
            let _ = tx
                .send(Ok(ChatModelStreamEvent::AssistantTextDelta {
                    delta: "live ".to_owned(),
                }))
                .await;
            let draft_observed = tokio::time::timeout(
                std::time::Duration::from_millis(500),
                wait_for_recorded_call(stream_delivery, "send:live "),
            )
            .await;
            if draft_observed.is_err() {
                let _ = tx
                    .send(Err(anyhow::anyhow!(
                        "stream draft was not sent before model stream continued"
                    )))
                    .await;
                return;
            }
            let _ = tx
                .send(Ok(ChatModelStreamEvent::AssistantTextDelta {
                    delta: "stream".to_owned(),
                }))
                .await;
            let _ = tx
                .send(Ok(ChatModelStreamEvent::MessageEnded {
                    finish_reason: Some("stop".to_owned()),
                }))
                .await;
        });
        Ok(Box::pin(ReceiverStream::new(rx)))
    }

    fn supports_streaming(&self) -> bool {
        true
    }

    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        ChatModelCapabilityMetadata {
            provider: "stream-hook-test".to_owned(),
            model: "stream-hook-model".to_owned(),
            streaming_state: "supported".to_owned(),
            streaming_unsupported_reason: None,
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
            max_context_units: None,
        }
    }
}

async fn wait_for_recorded_call(stream: Arc<ScriptedStreamDelivery>, expected: &str) {
    loop {
        if stream.recorded_calls().iter().any(|call| call == expected) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn task_completion_hook_uses_stream_when_enabled_and_capable() -> Result<()> {
    let fixture =
        build_feishu_stream_fixture_with_streaming_hook("hook1", None, supervisor_config(true, 1))
            .await?;

    let accepted = fixture
        .service
        .channel()
        .submit_channel_ingress(ChannelIngressRequest {
            adapter_id: "feishu.default".to_owned(),
            external_message_id: "hook1_msg".to_owned(),
            external_thread_id: fixture.external_thread_id.clone(),
            external_user_id: "ou_stream_user".to_owned(),
            text: "please answer through the streaming task completion hook".to_owned(),
            attachments_json: "[]".to_owned(),
            cursor: None,
            received_at: None,
            skill_names: vec![],
        })
        .await?;

    assert_eq!(accepted.task_lifecycle_state, "COMPLETED");
    assert_eq!(
        fixture.stream.recorded_calls(),
        vec![
            "send:hook ".to_owned(),
            "update:hook ".to_owned(),
            "update:hook streamed".to_owned(),
            "finalize:hook streamed".to_owned(),
        ]
    );
    let attempts = fixture
        .service
        .channel()
        .list_channel_delivery_attempts(10)
        .await?;
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].state, "SENT");
    assert_eq!(attempts[0].thread_binding_id, fixture.thread_binding_id);
    Ok(())
}

#[tokio::test]
async fn task_completion_hook_sends_draft_before_model_stream_finishes() -> Result<()> {
    let fixture = build_feishu_stream_fixture_with_gated_streaming_hook(
        "hook-live",
        None,
        supervisor_config(true, 1),
    )
    .await?;

    let accepted = fixture
        .service
        .channel()
        .submit_channel_ingress(ChannelIngressRequest {
            adapter_id: "feishu.default".to_owned(),
            external_message_id: "hook_live_msg".to_owned(),
            external_thread_id: fixture.external_thread_id.clone(),
            external_user_id: "ou_stream_user".to_owned(),
            text: "please answer through a live streaming supervisor".to_owned(),
            attachments_json: "[]".to_owned(),
            cursor: None,
            received_at: None,
            skill_names: vec![],
        })
        .await?;

    assert_eq!(accepted.task_lifecycle_state, "COMPLETED");
    assert_eq!(
        fixture.stream.recorded_calls(),
        vec![
            "send:live ".to_owned(),
            "update:live ".to_owned(),
            "update:live stream".to_owned(),
            "finalize:live stream".to_owned(),
        ]
    );
    Ok(())
}

#[tokio::test]
async fn task_completion_hook_abandons_draft_exactly_once_after_stream_failure() -> Result<()> {
    let fixture = build_feishu_stream_fixture_with_failing_streaming_hook(
        "hook-stream-failure",
        supervisor_config(true, 1),
    )
    .await?;

    fixture
        .service
        .channel()
        .submit_channel_ingress(ChannelIngressRequest {
            adapter_id: "feishu.default".to_owned(),
            external_message_id: "hook_stream_failure_msg".to_owned(),
            external_thread_id: fixture.external_thread_id.clone(),
            external_user_id: "ou_stream_user".to_owned(),
            text: "fail after publishing a partial draft".to_owned(),
            attachments_json: "[]".to_owned(),
            cursor: None,
            received_at: None,
            skill_names: vec![],
        })
        .await
        .expect_err("stream failure should fail channel task completion");

    let calls = fixture.stream.recorded_calls();
    assert_eq!(calls.iter().filter(|call| *call == "abandon").count(), 1);
    assert!(!calls.iter().any(|call| call.starts_with("finalize:")));
    Ok(())
}

#[tokio::test]
async fn task_completion_hook_ignores_historical_session_interrupt_after_resume() -> Result<()> {
    let fixture = build_feishu_stream_fixture_with_streaming_hook_bound_to_resumed_session(
        "hook-resumed",
        None,
        supervisor_config(true, 1),
    )
    .await?;

    let accepted = fixture
        .service
        .channel()
        .submit_channel_ingress(ChannelIngressRequest {
            adapter_id: "feishu.default".to_owned(),
            external_message_id: "hook_resumed_msg".to_owned(),
            external_thread_id: fixture.external_thread_id.clone(),
            external_user_id: "ou_stream_user".to_owned(),
            text: "please answer after a previous interrupt was resumed".to_owned(),
            attachments_json: "[]".to_owned(),
            cursor: None,
            received_at: None,
            skill_names: vec![],
        })
        .await?;

    assert_eq!(accepted.task_lifecycle_state, "COMPLETED");
    assert_eq!(
        fixture.stream.recorded_calls(),
        vec![
            "send:hook ".to_owned(),
            "update:hook ".to_owned(),
            "update:hook streamed".to_owned(),
            "finalize:hook streamed".to_owned(),
        ]
    );
    let attempts = fixture
        .service
        .channel()
        .list_channel_delivery_attempts(10)
        .await?;
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].state, "SENT");
    Ok(())
}

#[tokio::test]
async fn stream_draft_update_finalize_records_sent_attempt() -> Result<()> {
    let fixture = build_feishu_stream_fixture("stream-finalized", None).await?;
    let task_id = TaskId(Uuid::new_v4());
    let final_text = "hello streaming world".to_owned();

    let outcome = fixture
        .service
        .channel()
        .run_channel_stream_supervisor(ChannelStreamSupervisorInput {
            task_id: task_id.clone(),
            session_id: SessionId(Uuid::new_v4()),
            evidence: fixture.channel_prompt_evidence(&task_id, "stream-finalized-msg"),
            events: vec![
                assistant_delta_event(
                    SessionId(Uuid::new_v4()),
                    1,
                    task_id.clone(),
                    "hello ",
                    false,
                ),
                assistant_delta_event(
                    SessionId(Uuid::new_v4()),
                    2,
                    task_id.clone(),
                    "streaming world",
                    true,
                ),
                assistant_completed_event(SessionId(Uuid::new_v4()), 3, &final_text),
            ],
            final_assistant_text: final_text.clone(),
            config: supervisor_config(true, 1),
        })
        .await?;

    assert_eq!(outcome.terminal_state, "stream_finalized");
    assert!(outcome.fallback_reason.is_none());
    assert_eq!(
        fixture.stream.recorded_calls(),
        vec![
            "send:hello ".to_owned(),
            "update:hello ".to_owned(),
            "update:hello streaming world".to_owned(),
            format!("finalize:{final_text}"),
        ]
    );

    let attempts = fixture
        .service
        .channel()
        .list_channel_delivery_attempts(10)
        .await?;
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].state, "SENT");
    assert_eq!(attempts[0].thread_binding_id, fixture.thread_binding_id);
    assert_eq!(
        attempts[0].channel_trace_id.as_deref(),
        Some(fixture.channel_trace_id.as_str())
    );
    assert_eq!(
        attempts[0].provider_message_id_summary.as_deref(),
        Some("om:***raft")
    );
    Ok(())
}

#[tokio::test]
async fn stream_update_buffers_until_min_chars_delta_since_last_update() -> Result<()> {
    let fixture = build_feishu_stream_fixture("stream-buffer-min-delta", None).await?;
    let task_id = TaskId(Uuid::new_v4());
    let final_text = "hello".to_owned();
    let mut config = supervisor_config(true, 1);
    config.stream_min_chars_delta = 4;

    let outcome = fixture
        .service
        .channel()
        .run_channel_stream_supervisor(ChannelStreamSupervisorInput {
            task_id: task_id.clone(),
            session_id: SessionId(Uuid::new_v4()),
            evidence: fixture.channel_prompt_evidence(&task_id, "stream-buffer-min-delta-msg"),
            events: vec![
                assistant_delta_event(SessionId(Uuid::new_v4()), 1, task_id.clone(), "he", false),
                assistant_delta_event(SessionId(Uuid::new_v4()), 2, task_id.clone(), "ll", false),
                assistant_delta_event(SessionId(Uuid::new_v4()), 3, task_id.clone(), "o", true),
                assistant_completed_event(SessionId(Uuid::new_v4()), 4, &final_text),
            ],
            final_assistant_text: final_text.clone(),
            config,
        })
        .await?;

    assert_eq!(outcome.terminal_state, "stream_finalized");
    assert_eq!(
        fixture.stream.recorded_calls(),
        vec![
            "send:he".to_owned(),
            "update:hell".to_owned(),
            format!("finalize:{final_text}"),
        ]
    );
    Ok(())
}

#[tokio::test]
async fn stream_update_flushes_when_interval_elapsed_before_min_chars_delta() -> Result<()> {
    let fixture = build_feishu_stream_fixture("stream-buffer-interval", None).await?;
    let task_id = TaskId(Uuid::new_v4());
    let final_text = "hell".to_owned();
    let mut config = supervisor_config(true, 1);
    config.stream_min_chars_delta = 10;
    config.stream_update_interval_ms = 10;
    let started_at = OffsetDateTime::now_utc();

    let outcome = fixture
        .service
        .channel()
        .run_channel_stream_supervisor(ChannelStreamSupervisorInput {
            task_id: task_id.clone(),
            session_id: SessionId(Uuid::new_v4()),
            evidence: fixture.channel_prompt_evidence(&task_id, "stream-buffer-interval-msg"),
            events: vec![
                assistant_delta_event_at(
                    SessionId(Uuid::new_v4()),
                    1,
                    task_id.clone(),
                    "he",
                    false,
                    started_at,
                ),
                assistant_delta_event_at(
                    SessionId(Uuid::new_v4()),
                    2,
                    task_id.clone(),
                    "l",
                    false,
                    started_at + Duration::milliseconds(11),
                ),
                assistant_delta_event_at(
                    SessionId(Uuid::new_v4()),
                    3,
                    task_id.clone(),
                    "l",
                    true,
                    started_at + Duration::milliseconds(12),
                ),
                assistant_completed_event(SessionId(Uuid::new_v4()), 4, &final_text),
            ],
            final_assistant_text: final_text.clone(),
            config,
        })
        .await?;

    assert_eq!(outcome.terminal_state, "stream_finalized");
    assert_eq!(
        fixture.stream.recorded_calls(),
        vec![
            "send:he".to_owned(),
            "update:hel".to_owned(),
            format!("finalize:{final_text}"),
        ]
    );
    Ok(())
}

#[tokio::test]
async fn stream_finalize_success_does_not_queue_atomic_duplicate() -> Result<()> {
    let fixture = build_feishu_stream_fixture("stream-no-duplicate", None).await?;
    let task_id = TaskId(Uuid::new_v4());
    let evidence = fixture.channel_prompt_evidence(&task_id, "stream-no-duplicate-msg");

    fixture
        .service
        .channel()
        .run_channel_stream_supervisor(ChannelStreamSupervisorInput {
            task_id: task_id.clone(),
            session_id: SessionId(Uuid::new_v4()),
            evidence: evidence.clone(),
            events: vec![
                assistant_delta_event(
                    SessionId(Uuid::new_v4()),
                    1,
                    task_id.clone(),
                    "hello ",
                    false,
                ),
                assistant_completed_event(
                    SessionId(Uuid::new_v4()),
                    2,
                    "hello streaming duplicate",
                ),
            ],
            final_assistant_text: "hello streaming duplicate".to_owned(),
            config: supervisor_config(true, 1),
        })
        .await?;

    let linked = fixture
        .service
        .channel()
        .queue_channel_task_completion_delivery(
            task_id,
            evidence,
            "hello streaming duplicate".to_owned(),
        )
        .await?
        .expect("existing task delivery link");

    let attempts = fixture
        .service
        .channel()
        .list_channel_delivery_attempts(10)
        .await?;
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].state, "SENT");
    assert_eq!(linked.delivery_state, "LINKED");
    Ok(())
}

#[tokio::test]
async fn stream_edit_failure_latches_and_falls_back_to_outbox() -> Result<()> {
    let fixture = build_feishu_stream_fixture("stream-edit-fallback", Some(1)).await?;
    let task_id = TaskId(Uuid::new_v4());

    let outcome = fixture
        .service
        .channel()
        .run_channel_stream_supervisor(ChannelStreamSupervisorInput {
            task_id: task_id.clone(),
            session_id: SessionId(Uuid::new_v4()),
            evidence: fixture.channel_prompt_evidence(&task_id, "stream-edit-fallback-msg"),
            events: vec![
                assistant_delta_event(
                    SessionId(Uuid::new_v4()),
                    1,
                    task_id.clone(),
                    "hello ",
                    false,
                ),
                assistant_delta_event(
                    SessionId(Uuid::new_v4()),
                    2,
                    task_id.clone(),
                    "fallback",
                    true,
                ),
                assistant_completed_event(SessionId(Uuid::new_v4()), 3, "hello fallback"),
            ],
            final_assistant_text: "hello fallback".to_owned(),
            config: supervisor_config(true, 1),
        })
        .await?;

    assert_eq!(outcome.terminal_state, "atomic_fallback");
    assert_eq!(outcome.fallback_reason.as_deref(), Some("edit_disabled"));
    let calls = fixture.stream.recorded_calls();
    assert_eq!(
        calls,
        vec!["send:hello ".to_owned(), "update:hello ".to_owned()]
    );
    assert!(!calls.iter().any(|call| call.starts_with("finalize:")));

    let attempts = fixture
        .service
        .channel()
        .list_channel_delivery_attempts(10)
        .await?;
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].state, "QUEUED");
    Ok(())
}

#[tokio::test]
async fn stream_disabled_or_unsupported_uses_atomic_outbox() -> Result<()> {
    let disabled_fixture = build_feishu_stream_fixture("stream-disabled", None).await?;
    let disabled_task_id = TaskId(Uuid::new_v4());
    let disabled_outcome = disabled_fixture
        .service
        .channel()
        .run_channel_stream_supervisor(ChannelStreamSupervisorInput {
            task_id: disabled_task_id.clone(),
            session_id: SessionId(Uuid::new_v4()),
            evidence: disabled_fixture
                .channel_prompt_evidence(&disabled_task_id, "stream-disabled-msg"),
            events: vec![assistant_completed_event(
                SessionId(Uuid::new_v4()),
                1,
                "stream disabled fallback",
            )],
            final_assistant_text: "stream disabled fallback".to_owned(),
            config: supervisor_config(false, 1),
        })
        .await?;
    assert_eq!(disabled_outcome.terminal_state, "atomic_fallback");
    assert_eq!(
        disabled_outcome.fallback_reason.as_deref(),
        Some("stream_disabled")
    );
    assert!(disabled_fixture.stream.recorded_calls().is_empty());
    assert_eq!(
        disabled_fixture
            .service
            .channel()
            .list_channel_delivery_attempts(10)
            .await?
            .len(),
        1
    );

    let unsupported_fixture = build_email_stream_fixture("stream-unsupported").await?;
    let unsupported_task_id = TaskId(Uuid::new_v4());
    let unsupported_outcome = unsupported_fixture
        .service
        .channel()
        .run_channel_stream_supervisor(ChannelStreamSupervisorInput {
            task_id: unsupported_task_id.clone(),
            session_id: SessionId(Uuid::new_v4()),
            evidence: unsupported_fixture
                .channel_prompt_evidence(&unsupported_task_id, "stream-unsupported-msg"),
            events: vec![assistant_completed_event(
                SessionId(Uuid::new_v4()),
                1,
                "stream unsupported fallback",
            )],
            final_assistant_text: "stream unsupported fallback".to_owned(),
            config: supervisor_config(true, 1),
        })
        .await?;
    assert_eq!(unsupported_outcome.terminal_state, "atomic_fallback");
    assert_eq!(
        unsupported_outcome.fallback_reason.as_deref(),
        Some("channel.stream.unsupported_adapter")
    );
    let attempts = unsupported_fixture
        .service
        .channel()
        .list_channel_delivery_attempts(10)
        .await?;
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].state, "QUEUED");
    Ok(())
}

#[tokio::test]
async fn stream_missing_thread_binding_skips_without_delivery_attempt() -> Result<()> {
    let fixture = build_feishu_stream_fixture("stream-missing-thread-binding", None).await?;
    let task_id = TaskId(Uuid::new_v4());
    let mut evidence =
        fixture.channel_prompt_evidence(&task_id, "stream-missing-thread-binding-msg");
    evidence.thread_binding_id = None;

    let outcome = fixture
        .service
        .channel()
        .run_channel_stream_supervisor(ChannelStreamSupervisorInput {
            task_id,
            session_id: SessionId(Uuid::new_v4()),
            evidence,
            events: vec![assistant_completed_event(
                SessionId(Uuid::new_v4()),
                1,
                "stream missing thread binding",
            )],
            final_assistant_text: "stream missing thread binding".to_owned(),
            config: supervisor_config(true, 1),
        })
        .await?;

    assert_eq!(outcome.terminal_state, "skipped_missing_thread_binding");
    assert!(outcome.delivery.is_none());
    assert!(fixture.stream.recorded_calls().is_empty());
    assert!(fixture
        .service
        .channel()
        .list_channel_delivery_attempts(10)
        .await?
        .is_empty());
    Ok(())
}

#[tokio::test]
async fn stream_missing_config_uses_atomic_outbox() -> Result<()> {
    let fixture = build_feishu_stream_fixture_without_config("stream-missing-config", None).await?;
    let task_id = TaskId(Uuid::new_v4());

    let outcome = fixture
        .service
        .channel()
        .run_channel_stream_supervisor(ChannelStreamSupervisorInput {
            task_id: task_id.clone(),
            session_id: SessionId(Uuid::new_v4()),
            evidence: fixture.channel_prompt_evidence(&task_id, "stream-missing-config-msg"),
            events: vec![assistant_completed_event(
                SessionId(Uuid::new_v4()),
                1,
                "stream missing config fallback",
            )],
            final_assistant_text: "stream missing config fallback".to_owned(),
            config: supervisor_config(true, 1),
        })
        .await?;

    assert_eq!(outcome.terminal_state, "atomic_fallback");
    assert_eq!(
        outcome.fallback_reason.as_deref(),
        Some("stream_config_missing")
    );
    assert!(fixture.stream.recorded_calls().is_empty());
    let attempts = fixture
        .service
        .channel()
        .list_channel_delivery_attempts(10)
        .await?;
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].state, "QUEUED");
    Ok(())
}

#[tokio::test]
async fn interrupt_abandons_draft_without_partial_reply() -> Result<()> {
    let fixture = build_feishu_stream_fixture("stream-interrupted", None).await?;
    let task_id = TaskId(Uuid::new_v4());

    let outcome = fixture
        .service
        .channel()
        .run_channel_stream_supervisor(ChannelStreamSupervisorInput {
            task_id: task_id.clone(),
            session_id: SessionId(Uuid::new_v4()),
            evidence: fixture.channel_prompt_evidence(&task_id, "stream-interrupted-msg"),
            events: vec![
                assistant_delta_event(
                    SessionId(Uuid::new_v4()),
                    1,
                    task_id.clone(),
                    "partial reply",
                    false,
                ),
                task_state_changed_event(SessionId(Uuid::new_v4()), 2, &task_id, "CANCELED"),
                session_interrupted_event(SessionId(Uuid::new_v4()), 3),
                assistant_completed_event(SessionId(Uuid::new_v4()), 4, "partial reply"),
            ],
            final_assistant_text: "partial reply".to_owned(),
            config: supervisor_config(true, 1),
        })
        .await?;

    assert_eq!(outcome.terminal_state, "stream_abandoned");
    assert_eq!(
        outcome.fallback_reason.as_deref(),
        Some("interrupted_or_canceled")
    );
    assert_eq!(
        fixture.stream.recorded_calls(),
        vec!["send:partial reply".to_owned(), "abandon".to_owned()]
    );
    assert!(fixture
        .service
        .channel()
        .list_channel_delivery_attempts(10)
        .await?
        .is_empty());
    Ok(())
}

#[tokio::test]
async fn task_cancel_to_state_abandons_draft_without_partial_reply() -> Result<()> {
    let fixture = build_feishu_stream_fixture("stream-task-canceled", None).await?;
    let task_id = TaskId(Uuid::new_v4());

    let outcome = fixture
        .service
        .channel()
        .run_channel_stream_supervisor(ChannelStreamSupervisorInput {
            task_id: task_id.clone(),
            session_id: SessionId(Uuid::new_v4()),
            evidence: fixture.channel_prompt_evidence(&task_id, "stream-task-canceled-msg"),
            events: vec![
                assistant_delta_event(
                    SessionId(Uuid::new_v4()),
                    1,
                    task_id.clone(),
                    "partial reply",
                    false,
                ),
                task_state_changed_event(SessionId(Uuid::new_v4()), 2, &task_id, "CANCELED"),
                assistant_completed_event(SessionId(Uuid::new_v4()), 3, "partial reply"),
            ],
            final_assistant_text: "partial reply".to_owned(),
            config: supervisor_config(true, 1),
        })
        .await?;

    assert_eq!(outcome.terminal_state, "stream_abandoned");
    assert_eq!(
        outcome.fallback_reason.as_deref(),
        Some("interrupted_or_canceled")
    );
    assert_eq!(
        fixture.stream.recorded_calls(),
        vec!["send:partial reply".to_owned(), "abandon".to_owned()]
    );
    assert!(fixture
        .service
        .channel()
        .list_channel_delivery_attempts(10)
        .await?
        .is_empty());
    Ok(())
}

#[tokio::test]
async fn empty_final_text_skips_channel_delivery_with_redaction_safe_reason() -> Result<()> {
    let fixture = build_feishu_stream_fixture("stream-empty-final", None).await?;
    let task_id = TaskId(Uuid::new_v4());

    let outcome = fixture
        .service
        .channel()
        .run_channel_stream_supervisor(ChannelStreamSupervisorInput {
            task_id: task_id.clone(),
            session_id: SessionId(Uuid::new_v4()),
            evidence: fixture.channel_prompt_evidence(&task_id, "stream-empty-final-msg"),
            events: vec![],
            final_assistant_text: "   ".to_owned(),
            config: supervisor_config(true, 1),
        })
        .await?;

    assert_eq!(outcome.terminal_state, "skipped_empty_final_text");
    assert_eq!(outcome.fallback_reason.as_deref(), Some("empty_final_text"));
    assert!(fixture.stream.recorded_calls().is_empty());
    assert!(fixture
        .service
        .channel()
        .list_channel_delivery_attempts(10)
        .await?
        .is_empty());
    Ok(())
}

#[tokio::test]
async fn model_reliability_failure_queues_one_safe_terminal_message() -> Result<()> {
    let fixture = build_feishu_stream_fixture("model-reliability-failure", None).await?;
    let task_id = TaskId(Uuid::new_v4());
    let session_id = SessionId(Uuid::new_v4());
    let outcome = fixture
        .service
        .channel()
        .run_channel_stream_supervisor(ChannelStreamSupervisorInput {
            task_id: task_id.clone(),
            session_id: session_id.clone(),
            evidence: fixture.channel_prompt_evidence(&task_id, "model-reliability-failure-msg"),
            events: vec![assistant_failed_event(
                session_id,
                1,
                &task_id,
                "unavailable",
                "provider.internal Bearer secret",
            )],
            final_assistant_text: "provider.internal Bearer secret".to_owned(),
            config: supervisor_config(true, 1),
        })
        .await?;

    assert_eq!(outcome.terminal_state, "stream_finalized");
    let calls = fixture.stream.recorded_calls();
    assert_eq!(calls.len(), 3);
    let rendered = calls.join("\n");
    assert!(rendered.contains("temporarily unavailable"));
    assert!(!rendered.contains("provider.internal"));
    assert!(!rendered.contains("Bearer secret"));
    Ok(())
}

#[tokio::test]
async fn model_reliability_interruption_preserves_bounded_partial_output() -> Result<()> {
    let fixture = build_feishu_stream_fixture("model-reliability-interrupted", None).await?;
    let task_id = TaskId(Uuid::new_v4());
    let session_id = SessionId(Uuid::new_v4());
    let partial_text = "p".repeat(4_100);
    let outcome = fixture
        .service
        .channel()
        .run_channel_stream_supervisor(ChannelStreamSupervisorInput {
            task_id: task_id.clone(),
            session_id: session_id.clone(),
            evidence: fixture
                .channel_prompt_evidence(&task_id, "model-reliability-interrupted-msg"),
            events: vec![assistant_interrupted_event(
                session_id,
                1,
                &task_id,
                &partial_text,
            )],
            final_assistant_text: String::new(),
            config: supervisor_config(true, 1),
        })
        .await?;

    assert_eq!(outcome.terminal_state, "stream_finalized");
    let calls = fixture.stream.recorded_calls();
    assert_eq!(calls.len(), 3);
    let rendered = calls.join("\n");
    assert!(rendered.contains("[partial output truncated]"));
    assert!(!rendered.contains(&"p".repeat(4_001)));
    Ok(())
}

#[tokio::test]
async fn stream_handle_and_outcome_do_not_render_provider_secrets() -> Result<()> {
    let fixture = build_feishu_stream_fixture("stream-redaction", None).await?;
    fixture
        .stream
        .set_provider_draft_id("om_raw_provider_secret_1234567890");
    let task_id = TaskId(Uuid::new_v4());
    let outcome = fixture
        .service
        .channel()
        .run_channel_stream_supervisor(ChannelStreamSupervisorInput {
            task_id: task_id.clone(),
            session_id: SessionId(Uuid::new_v4()),
            evidence: fixture.channel_prompt_evidence(&task_id, "stream-redaction-msg"),
            events: vec![assistant_completed_event(
                SessionId(Uuid::new_v4()),
                1,
                "redaction safe final",
            )],
            final_assistant_text: "redaction safe final".to_owned(),
            config: supervisor_config(true, 1),
        })
        .await?;

    let handle = DraftHandle::new(
        "feishu.default".to_owned(),
        fixture.thread_binding_id.clone(),
        fixture.external_thread_id.clone(),
        "om_raw_provider_secret_1234567890".to_owned(),
    );
    let rendered = format!(
        "{:?}\n{}\n{:?}",
        handle,
        serde_json::to_string(&handle)?,
        outcome
    );
    assert!(rendered.contains(CHANNEL_STREAM_DELIVERY_REDACTION_MARKER));
    for forbidden in [
        "om_raw_provider_secret_1234567890",
        "tenant_access_token",
        "app_secret",
        "raw_response",
        "Bearer ",
    ] {
        assert!(!rendered.contains(forbidden), "leaked {forbidden}");
    }
    Ok(())
}

struct FeishuStreamFixture {
    service: zen_agent_app::ZenAgentApp,
    stream: Arc<ScriptedStreamDelivery>,
    external_thread_id: String,
    thread_binding_id: String,
    channel_trace_id: String,
}

impl FeishuStreamFixture {
    fn channel_prompt_evidence(
        &self,
        task_id: &TaskId,
        external_message_id: &str,
    ) -> ChannelPromptEvidenceRecordedPayload {
        ChannelPromptEvidenceRecordedPayload {
            task_id: task_id.0.to_string(),
            channel_trace_id: Some(self.channel_trace_id.clone()),
            adapter_id: "feishu.default".to_owned(),
            channel_kind: "FEISHU".to_owned(),
            risk_class: "TEAM_COLLABORATION".to_owned(),
            external_message_id: external_message_id.to_owned(),
            external_thread_id: self.external_thread_id.clone(),
            external_user_id: "ou_stream_user".to_owned(),
            identity_binding_id: None,
            thread_binding_id: Some(self.thread_binding_id.clone()),
            binding_state: "ACTIVE".to_owned(),
            attachment_skipped_reason: None,
            ingress_diagnostic_id: None,
            source_ingress_event_id: None,
            delivery_target: Some("feishu.default:chat:wrong-thread".to_owned()),
        }
    }
}

struct EmailStreamFixture {
    service: zen_agent_app::ZenAgentApp,
    external_thread_id: String,
    thread_binding_id: String,
    channel_trace_id: String,
}

impl EmailStreamFixture {
    fn channel_prompt_evidence(
        &self,
        task_id: &TaskId,
        external_message_id: &str,
    ) -> ChannelPromptEvidenceRecordedPayload {
        ChannelPromptEvidenceRecordedPayload {
            task_id: task_id.0.to_string(),
            channel_trace_id: Some(self.channel_trace_id.clone()),
            adapter_id: "email.default".to_owned(),
            channel_kind: "EMAIL".to_owned(),
            risk_class: "ASYNC_PERSONAL".to_owned(),
            external_message_id: external_message_id.to_owned(),
            external_thread_id: self.external_thread_id.clone(),
            external_user_id: "pilot@example.com".to_owned(),
            identity_binding_id: None,
            thread_binding_id: Some(self.thread_binding_id.clone()),
            binding_state: "ACTIVE".to_owned(),
            attachment_skipped_reason: None,
            ingress_diagnostic_id: None,
            source_ingress_event_id: None,
            delivery_target: Some("email.default:email:wrong-thread".to_owned()),
        }
    }
}

async fn build_feishu_stream_fixture(
    name: &str,
    fail_update_after: Option<usize>,
) -> Result<FeishuStreamFixture> {
    build_feishu_stream_fixture_with_config(name, fail_update_after, true).await
}

async fn build_feishu_stream_fixture_without_config(
    name: &str,
    fail_update_after: Option<usize>,
) -> Result<FeishuStreamFixture> {
    build_feishu_stream_fixture_with_config(name, fail_update_after, false).await
}

async fn build_feishu_stream_fixture_with_config(
    name: &str,
    fail_update_after: Option<usize>,
    include_config: bool,
) -> Result<FeishuStreamFixture> {
    let stream = Arc::new(ScriptedStreamDelivery::default());
    stream.set_fail_update_after(fail_update_after);
    let registry = zen_agent_channel_composition::ChannelTransportRegistry::default()
        .with_feishu_stream_for_test(stream.clone());
    let service = RuntimeTestBuilder::sqlite()
        .with_channel_transport_registry(Arc::new(registry))
        .build_app()
        .await?;
    finish_feishu_stream_fixture_setup(name, include_config, stream, service, None).await
}

async fn build_feishu_stream_fixture_with_streaming_hook(
    name: &str,
    fail_update_after: Option<usize>,
    stream_config: ChannelStreamSupervisorConfig,
) -> Result<FeishuStreamFixture> {
    let stream = Arc::new(ScriptedStreamDelivery::default());
    stream.set_fail_update_after(fail_update_after);
    let registry = zen_agent_channel_composition::ChannelTransportRegistry::default()
        .with_feishu_stream_for_test(stream.clone());
    let database_url = temp_sqlite_database_url(name);
    let workspace_root = std::env::temp_dir().join(format!("zen-agent-{name}-workspace"));
    let service = RuntimeBuilder::sqlite_defaults()
        .with_database_url(database_url)
        .with_workspace_root(workspace_root)
        .with_channel_transport_registry(Arc::new(registry))
        .with_channel_streaming_config_for_test(stream_config)
        .build_with_chat_model(PlannedStreamingChatModel)
        .await?;
    finish_feishu_stream_fixture_setup(name, true, stream, service, None).await
}

async fn build_feishu_stream_fixture_with_gated_streaming_hook(
    name: &str,
    fail_update_after: Option<usize>,
    stream_config: ChannelStreamSupervisorConfig,
) -> Result<FeishuStreamFixture> {
    let stream = Arc::new(ScriptedStreamDelivery::default());
    stream.set_fail_update_after(fail_update_after);
    let registry = zen_agent_channel_composition::ChannelTransportRegistry::default()
        .with_feishu_stream_for_test(stream.clone());
    let database_url = temp_sqlite_database_url(name);
    let workspace_root = std::env::temp_dir().join(format!("zen-agent-{name}-workspace"));
    let service = RuntimeBuilder::sqlite_defaults()
        .with_database_url(database_url)
        .with_workspace_root(workspace_root)
        .with_channel_transport_registry(Arc::new(registry))
        .with_channel_streaming_config_for_test(stream_config)
        .build_with_chat_model(GatedStreamingChatModel {
            stream: stream.clone(),
        })
        .await?;
    finish_feishu_stream_fixture_setup(name, true, stream, service, None).await
}

async fn build_feishu_stream_fixture_with_failing_streaming_hook(
    name: &str,
    stream_config: ChannelStreamSupervisorConfig,
) -> Result<FeishuStreamFixture> {
    let stream = Arc::new(ScriptedStreamDelivery::default());
    let registry = zen_agent_channel_composition::ChannelTransportRegistry::default()
        .with_feishu_stream_for_test(stream.clone());
    let database_url = temp_sqlite_database_url(name);
    let workspace_root = std::env::temp_dir().join(format!("zen-agent-{name}-workspace"));
    let service = RuntimeBuilder::sqlite_defaults()
        .with_database_url(database_url)
        .with_workspace_root(workspace_root)
        .with_channel_transport_registry(Arc::new(registry))
        .with_channel_streaming_config_for_test(stream_config)
        .build_with_chat_model(FailingStreamingChatModel)
        .await?;
    finish_feishu_stream_fixture_setup(name, true, stream, service, None).await
}

async fn build_feishu_stream_fixture_with_streaming_hook_bound_to_resumed_session(
    name: &str,
    fail_update_after: Option<usize>,
    stream_config: ChannelStreamSupervisorConfig,
) -> Result<FeishuStreamFixture> {
    let stream = Arc::new(ScriptedStreamDelivery::default());
    stream.set_fail_update_after(fail_update_after);
    let registry = zen_agent_channel_composition::ChannelTransportRegistry::default()
        .with_feishu_stream_for_test(stream.clone());
    let database_url = temp_sqlite_database_url(name);
    let workspace_root = std::env::temp_dir().join(format!("zen-agent-{name}-workspace"));
    let service = RuntimeBuilder::sqlite_defaults()
        .with_database_url(database_url)
        .with_workspace_root(workspace_root)
        .with_channel_transport_registry(Arc::new(registry))
        .with_channel_streaming_config_for_test(stream_config)
        .build_with_chat_model(PlannedStreamingChatModel)
        .await?;
    let started = service.session().start_session().await?;
    service
        .session()
        .interrupt_session(started.session_id.clone())
        .await?;
    service
        .session()
        .resume_session(started.session_id.clone())
        .await?;
    finish_feishu_stream_fixture_setup(name, true, stream, service, Some(started.session_id)).await
}

async fn finish_feishu_stream_fixture_setup(
    name: &str,
    include_config: bool,
    stream: Arc<ScriptedStreamDelivery>,
    service: zen_agent_app::ZenAgentApp,
    session_id: Option<String>,
) -> Result<FeishuStreamFixture> {
    service.channel().ensure_builtin_channel_seeds().await?;
    service
        .channel()
        .enable_channel_by_adapter_id("feishu.default")
        .await?;
    if include_config {
        service
            .channel()
            .upsert_feishu_channel_config(feishu_delivery_config("feishu.default"))
            .await?;
    }
    let external_thread_id = format!("oc_{name}");
    let trace_seed = service
        .channel()
        .submit_channel_ingress(ChannelIngressRequest {
            adapter_id: "feishu.default".to_owned(),
            external_message_id: format!("{name}-trace-seed"),
            external_thread_id: external_thread_id.clone(),
            external_user_id: "ou_stream_user".to_owned(),
            text: "trace seed".to_owned(),
            attachments_json: "[]".to_owned(),
            cursor: None,
            received_at: None,
            skill_names: vec![],
        })
        .await?;
    let channel_trace_id = trace_seed.channel_trace_id.expect("trace seed id");
    service
        .channel()
        .approve_channel_binding(ChannelBindingReviewRequest {
            adapter_id: "feishu.default".to_owned(),
            external_user_id: "ou_stream_user".to_owned(),
            external_thread_id: external_thread_id.clone(),
            workspace_id: "default".to_owned(),
            session_id,
            reason: "approve stream supervisor fixture".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;
    let thread_binding_id = service
        .channel()
        .list_channel_thread_bindings(Some("feishu.default"))
        .await?
        .into_iter()
        .find(|binding| binding.external_thread_id == external_thread_id)
        .expect("fixture thread binding")
        .thread_binding_id;

    Ok(FeishuStreamFixture {
        service,
        stream,
        external_thread_id,
        thread_binding_id,
        channel_trace_id,
    })
}

fn temp_sqlite_database_url(name: &str) -> String {
    let path = std::env::temp_dir().join(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}

async fn build_email_stream_fixture(name: &str) -> Result<EmailStreamFixture> {
    let service = RuntimeTestBuilder::sqlite().build_app().await?;
    service.channel().ensure_builtin_channel_seeds().await?;
    service
        .channel()
        .enable_channel_by_adapter_id("email.default")
        .await?;
    let external_thread_id = format!("subject:{name}");
    let trace_seed = service
        .channel()
        .submit_channel_ingress(ChannelIngressRequest {
            adapter_id: "email.default".to_owned(),
            external_message_id: format!("{name}-trace-seed"),
            external_thread_id: external_thread_id.clone(),
            external_user_id: "pilot@example.com".to_owned(),
            text: "trace seed".to_owned(),
            attachments_json: "[]".to_owned(),
            cursor: None,
            received_at: None,
            skill_names: vec![],
        })
        .await?;
    let channel_trace_id = trace_seed.channel_trace_id.expect("trace seed id");
    service
        .channel()
        .approve_channel_binding(ChannelBindingReviewRequest {
            adapter_id: "email.default".to_owned(),
            external_user_id: "pilot@example.com".to_owned(),
            external_thread_id: external_thread_id.clone(),
            workspace_id: "default".to_owned(),
            session_id: None,
            reason: "approve unsupported stream fixture".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;
    let thread_binding_id = service
        .channel()
        .list_channel_thread_bindings(Some("email.default"))
        .await?
        .into_iter()
        .find(|binding| binding.external_thread_id == external_thread_id)
        .expect("fixture thread binding")
        .thread_binding_id;

    Ok(EmailStreamFixture {
        service,
        external_thread_id,
        thread_binding_id,
        channel_trace_id,
    })
}

fn assistant_delta_event(
    session_id: SessionId,
    seq: i64,
    task_id: TaskId,
    text: &str,
    is_final: bool,
) -> RuntimeEventRecord {
    assistant_delta_event_at(
        session_id,
        seq,
        task_id,
        text,
        is_final,
        OffsetDateTime::now_utc(),
    )
}

fn assistant_delta_event_at(
    session_id: SessionId,
    seq: i64,
    task_id: TaskId,
    text: &str,
    is_final: bool,
    recorded_at: OffsetDateTime,
) -> RuntimeEventRecord {
    RuntimeEventRecord {
        event_id: RuntimeEventId(Uuid::new_v4()),
        session_id,
        sequence_no: seq,
        event_kind: RuntimeEventKind::AssistantDelta,
        payload_json: serde_json::to_string(&AssistantDeltaPayload {
            turn_id: String::new(),
            task_id: task_id.0.to_string(),
            delta_text: text.to_owned(),
            delta_index: seq as u32,
            is_final_delta: is_final,
        })
        .expect("assistant delta payload"),
        recorded_at,
    }
}

fn assistant_completed_event(session_id: SessionId, seq: i64, text: &str) -> RuntimeEventRecord {
    RuntimeEventRecord {
        event_id: RuntimeEventId(Uuid::new_v4()),
        session_id,
        sequence_no: seq,
        event_kind: RuntimeEventKind::AssistantTurnCompleted,
        payload_json: serde_json::to_string(&AssistantTurnCompletedPayload {
            task_id: String::new(),
            turn_id: String::new(),
            assistant_text: text.to_owned(),
        })
        .expect("assistant completed payload"),
        recorded_at: OffsetDateTime::now_utc(),
    }
}

fn assistant_failed_event(
    session_id: SessionId,
    seq: i64,
    task_id: &TaskId,
    category: &str,
    display_message: &str,
) -> RuntimeEventRecord {
    RuntimeEventRecord {
        event_id: RuntimeEventId(Uuid::new_v4()),
        session_id,
        sequence_no: seq,
        event_kind: RuntimeEventKind::AssistantTurnFailed,
        payload_json: serde_json::to_string(&AssistantTurnFailedPayload {
            task_id: task_id.0.to_string(),
            turn_id: String::new(),
            category: category.to_owned(),
            exhausted: true,
            recovery_path: "retry".to_owned(),
            provider: "provider.internal".to_owned(),
            model: "secret-model".to_owned(),
            display_message: display_message.to_owned(),
        })
        .expect("assistant failed payload"),
        recorded_at: OffsetDateTime::now_utc(),
    }
}

fn assistant_interrupted_event(
    session_id: SessionId,
    seq: i64,
    task_id: &TaskId,
    partial_text: &str,
) -> RuntimeEventRecord {
    RuntimeEventRecord {
        event_id: RuntimeEventId(Uuid::new_v4()),
        session_id,
        sequence_no: seq,
        event_kind: RuntimeEventKind::AssistantTurnInterrupted,
        payload_json: serde_json::to_string(&AssistantTurnInterruptedPayload {
            task_id: task_id.0.to_string(),
            turn_id: String::new(),
            category: "timeout".to_owned(),
            display_message: "provider timeout: Bearer secret".to_owned(),
            partial_text: partial_text.to_owned(),
            partial_output_preserved: true,
            recovery_path: "interrupted".to_owned(),
        })
        .expect("assistant interrupted payload"),
        recorded_at: OffsetDateTime::now_utc(),
    }
}

fn session_interrupted_event(session_id: SessionId, seq: i64) -> RuntimeEventRecord {
    RuntimeEventRecord {
        event_id: RuntimeEventId(Uuid::new_v4()),
        session_id,
        sequence_no: seq,
        event_kind: RuntimeEventKind::SessionInterrupted,
        payload_json: serde_json::json!({
            "reason": "test interrupt",
        })
        .to_string(),
        recorded_at: OffsetDateTime::now_utc(),
    }
}

fn task_state_changed_event(
    session_id: SessionId,
    seq: i64,
    task_id: &TaskId,
    new_state: &str,
) -> RuntimeEventRecord {
    RuntimeEventRecord {
        event_id: RuntimeEventId(Uuid::new_v4()),
        session_id,
        sequence_no: seq,
        event_kind: RuntimeEventKind::TaskStateChanged,
        payload_json: serde_json::json!({
            "task_id": task_id.0.to_string(),
            "from_state": "RUNNING",
            "to_state": new_state,
            "reason": "test transition",
        })
        .to_string(),
        recorded_at: OffsetDateTime::now_utc(),
    }
}

fn supervisor_config(enabled: bool, edit_failure_threshold: u32) -> ChannelStreamSupervisorConfig {
    ChannelStreamSupervisorConfig {
        enabled,
        stream_update_interval_ms: 1_500,
        stream_min_chars_delta: 1,
        edit_failure_threshold,
        timeout_ms: 1_000,
    }
}

fn feishu_delivery_config(adapter_id: &str) -> FeishuChannelConfig {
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
