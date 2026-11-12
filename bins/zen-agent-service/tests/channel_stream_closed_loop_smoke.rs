use anyhow::Result;
use async_trait::async_trait;
use std::sync::{Arc, Mutex};
use uuid::Uuid;
use zen_agent_app::{
    ChannelBindingReviewRequest, ChannelIngressRequest, ChannelStreamSupervisorConfig,
    RuntimeBuilder,
};
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, ChatModelStreamEvent,
    FeishuCallbackEventMode, FeishuChannelConfig, FeishuChannelConfigId,
    FeishuChannelReadinessState, FeishuChannelReasonCode, ModelMessage,
};
use zen_agent_ports::{
    ChannelStreamAbandonRequest, ChannelStreamDeliveryPort, ChannelStreamDraftRequest,
    ChannelStreamDraftResult, ChannelStreamFinalizeRequest, ChannelStreamUpdateRequest,
    ChatModelCapabilityMetadata, ChatModelPort, ChatModelStream, DraftHandle,
    CHANNEL_STREAM_DELIVERY_REDACTION_MARKER,
};

#[derive(Default)]
struct RecordingStreamDelivery {
    calls: Mutex<Vec<String>>,
}

impl RecordingStreamDelivery {
    fn calls(&self) -> Vec<String> {
        self.calls.lock().expect("calls mutex").clone()
    }
}

#[async_trait]
impl ChannelStreamDeliveryPort for RecordingStreamDelivery {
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
                "om-provider-draft-secret-value".to_owned(),
            ),
            provider_message_id_summary: Some("om:***raft".to_owned()),
            adapter_payload_hash: "sha256:release-stream-draft".to_owned(),
            redaction_marker: CHANNEL_STREAM_DELIVERY_REDACTION_MARKER.to_owned(),
            message: None,
        })
    }

    async fn update_draft(&self, request: ChannelStreamUpdateRequest) -> Result<()> {
        self.calls
            .lock()
            .expect("calls mutex")
            .push(format!("update:{}", request.text));
        Ok(())
    }

    async fn finalize_draft(&self, request: ChannelStreamFinalizeRequest) -> Result<()> {
        self.calls
            .lock()
            .expect("calls mutex")
            .push(format!("finalize:{}", request.text));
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
struct ReleaseStreamingChatModel;

#[async_trait]
impl ChatModelPort for ReleaseStreamingChatModel {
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
                delta: "release ".to_owned(),
            }),
            Ok(ChatModelStreamEvent::AssistantTextDelta {
                delta: "stream".to_owned(),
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
            provider: "release-stream-test".to_owned(),
            model: "release-stream-model".to_owned(),
            streaming_state: "supported".to_owned(),
            streaming_unsupported_reason: None,
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
            max_context_units: None,
        }
    }
}

#[tokio::test]
async fn feishu_stream_path_finalizes_or_falls_back_under_explicit_config() -> Result<()> {
    let stream_delivery = Arc::new(RecordingStreamDelivery::default());
    let registry = zen_agent_channel_composition::ChannelTransportRegistry::default()
        .with_feishu_stream_for_test(stream_delivery.clone());
    let database_url = temp_sqlite_database_url("v0-11-2-release-stream");
    let workspace_root = std::env::temp_dir().join(format!(
        "zen-agent-v0-11-2-release-stream-{}",
        Uuid::new_v4()
    ));
    let service = RuntimeBuilder::sqlite_defaults()
        .with_database_url(database_url)
        .with_workspace_root(workspace_root)
        .with_channel_transport_registry(Arc::new(registry))
        .with_channel_streaming_config_for_test(ChannelStreamSupervisorConfig {
            enabled: true,
            stream_update_interval_ms: 1,
            stream_min_chars_delta: 1,
            edit_failure_threshold: 2,
            timeout_ms: 1_000,
        })
        .build_with_chat_model(ReleaseStreamingChatModel)
        .await?;
    service.channel().ensure_builtin_channel_seeds().await?;
    service
        .channel()
        .enable_channel_by_adapter_id("feishu.default")
        .await?;
    service
        .channel()
        .upsert_feishu_channel_config(feishu_delivery_config("feishu.default"))
        .await?;
    service
        .channel()
        .approve_channel_binding(ChannelBindingReviewRequest {
            adapter_id: "feishu.default".to_owned(),
            external_user_id: "ou_release_stream_user".to_owned(),
            external_thread_id: "oc_release_stream_chat".to_owned(),
            workspace_id: "default".to_owned(),
            session_id: None,
            reason: "v0.11.2 release stream smoke".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;

    let accepted = service
        .channel()
        .submit_channel_ingress(ChannelIngressRequest {
            adapter_id: "feishu.default".to_owned(),
            external_message_id: format!("om_release_stream_{}", Uuid::new_v4()),
            external_thread_id: "oc_release_stream_chat".to_owned(),
            external_user_id: "ou_release_stream_user".to_owned(),
            text: "produce release stream response".to_owned(),
            attachments_json: "[]".to_owned(),
            cursor: None,
            received_at: None,
            skill_names: vec![],
        })
        .await?;

    let task = service
        .task()
        .get_task(accepted.task_id.clone())
        .await?
        .expect("task");
    assert_eq!(task.lifecycle_state, "COMPLETED");

    let calls = stream_delivery.calls();
    assert!(
        calls.iter().any(|call| call.starts_with("send:")),
        "missing stream draft call"
    );
    assert!(
        calls.iter().any(|call| call.starts_with("finalize:")),
        "missing stream finalize call"
    );

    let attempts = service.channel().list_channel_delivery_attempts(10).await?;
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].state, "SENT");
    let rendered = format!("{attempts:?}\n{calls:?}");
    assert!(!rendered.contains("om-provider-draft-secret-value"));
    assert!(!rendered.contains("tenant_access_token"));
    assert!(!rendered.contains("app_secret"));
    assert!(!rendered.contains("Bearer "));
    Ok(())
}

fn temp_sqlite_database_url(name: &str) -> String {
    let path = std::env::temp_dir().join(format!("zen-agent-{name}-{}.sqlite", Uuid::new_v4()));
    format!("sqlite://{}?mode=rwc", path.display())
}

fn feishu_delivery_config(adapter_id: &str) -> FeishuChannelConfig {
    let now = time::OffsetDateTime::now_utc();
    FeishuChannelConfig {
        app_id: None,
        tenant_key: None,
        config_id: FeishuChannelConfigId(Uuid::new_v4()),
        adapter_id: adapter_id.to_owned(),
        tenant_key_summary: "tenant:***test".to_owned(),
        app_id_summary: "cli_a***test".to_owned(),
        app_secret_ref: "credential.channel.feishu.app_secret".to_owned(),
        verification_token_ref: "credential.channel.feishu.verification_token".to_owned(),
        encrypt_key_ref: None,
        encrypted_callback_enabled: false,
        bot_user_id_summary: "ou_***bot".to_owned(),
        base_url_host_summary: "open.feishu.cn".to_owned(),
        callback_public_url_summary: "https://agent.example.com/feishu/callback".to_owned(),
        event_mode: FeishuCallbackEventMode::CallbackHttp,
        enabled_event_types: vec!["im.message.receive_v1".to_owned()],
        allowed_chat_types: vec!["group".to_owned()],
        outbound_text_enabled: true,
        network_egress_policy_ref: Some("network.egress.feishu.test".to_owned()),
        trust_policy_ref: Some("trust.channel.feishu.test".to_owned()),
        readiness_state: FeishuChannelReadinessState::Ready,
        reason_code: FeishuChannelReasonCode::ConfigReady,
        created_at: now,
        updated_at: now,
    }
}
