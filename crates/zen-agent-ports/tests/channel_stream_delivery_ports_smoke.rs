use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    FeishuCallbackEventMode, FeishuChannelConfig, FeishuChannelConfigId,
    FeishuChannelReadinessState, FeishuChannelReasonCode,
};
use zen_agent_ports::{
    ChannelStreamAbandonRequest, ChannelStreamCapability, ChannelStreamDeliveryPort,
    ChannelStreamDraftRequest, ChannelStreamDraftResult, ChannelStreamFinalizeRequest,
    ChannelStreamUpdateRequest, DraftHandle, CHANNEL_STREAM_DELIVERY_REDACTION_MARKER,
};

#[derive(Clone, Default)]
struct NoopStreamDelivery;

#[async_trait]
impl ChannelStreamDeliveryPort for NoopStreamDelivery {
    async fn send_draft(
        &self,
        request: ChannelStreamDraftRequest,
    ) -> anyhow::Result<ChannelStreamDraftResult> {
        assert_eq!(request.config.app_id_summary, "cli_a***ports");
        assert_eq!(
            request.config.app_secret_ref,
            "credential://ports/feishu/app-secret"
        );
        Ok(ChannelStreamDraftResult {
            adapter_id: request.adapter_id.clone(),
            handle: DraftHandle::new(
                request.adapter_id,
                request.thread_binding_id,
                request.external_thread_id,
                "provider-draft-id-fixture".to_owned(),
            ),
            provider_message_id_summary: Some("om:***raft".to_owned()),
            adapter_payload_hash:
                "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_owned(),
            redaction_marker: CHANNEL_STREAM_DELIVERY_REDACTION_MARKER.to_owned(),
            message: Some("draft created".to_owned()),
        })
    }

    async fn update_draft(&self, request: ChannelStreamUpdateRequest) -> anyhow::Result<()> {
        assert_eq!(request.handle.adapter_id(), "feishu.default");
        assert_eq!(request.config.app_id_summary, "cli_a***ports");
        assert_eq!(request.text, "hello updated");
        Ok(())
    }

    async fn finalize_draft(&self, request: ChannelStreamFinalizeRequest) -> anyhow::Result<()> {
        assert_eq!(request.handle.adapter_id(), "feishu.default");
        assert_eq!(
            request.config.app_secret_ref,
            "credential://ports/feishu/app-secret"
        );
        assert_eq!(request.text, "hello final");
        Ok(())
    }

    async fn abandon_draft(&self, request: ChannelStreamAbandonRequest) -> anyhow::Result<()> {
        assert_eq!(request.handle.adapter_id(), "feishu.default");
        assert_eq!(request.config.app_id_summary, "cli_a***ports");
        Ok(())
    }
}

#[tokio::test]
async fn stream_delivery_contract_exposes_draft_lifecycle() -> anyhow::Result<()> {
    let transport = NoopStreamDelivery;
    let result = transport
        .send_draft(ChannelStreamDraftRequest {
            adapter_id: "feishu.default".to_owned(),
            config: feishu_config("feishu.default"),
            thread_binding_id: "thread-binding-1".to_owned(),
            external_thread_id: "oc_fixture_chat".to_owned(),
            receive_id_type: "chat_id".to_owned(),
            text: "hello draft".to_owned(),
            timeout_ms: 1_000,
        })
        .await?;

    assert_eq!(result.adapter_id, "feishu.default");
    assert_eq!(result.handle.adapter_id(), "feishu.default");
    assert_eq!(result.handle.thread_binding_id(), "thread-binding-1");
    assert_eq!(result.handle.external_thread_id(), "oc_fixture_chat");

    transport
        .update_draft(ChannelStreamUpdateRequest {
            config: feishu_config("feishu.default"),
            handle: result.handle.clone(),
            text: "hello updated".to_owned(),
            timeout_ms: 1_000,
        })
        .await?;
    transport
        .finalize_draft(ChannelStreamFinalizeRequest {
            config: feishu_config("feishu.default"),
            handle: result.handle.clone(),
            text: "hello final".to_owned(),
            timeout_ms: 1_000,
        })
        .await?;
    transport
        .abandon_draft(ChannelStreamAbandonRequest {
            config: feishu_config("feishu.default"),
            handle: result.handle,
            timeout_ms: 1_000,
        })
        .await?;
    Ok(())
}

#[test]
fn draft_handle_debug_and_json_are_redacted() -> anyhow::Result<()> {
    let handle = DraftHandle::new(
        "feishu.default".to_owned(),
        "thread-binding-1".to_owned(),
        "oc_fixture_chat".to_owned(),
        "om_raw_provider_draft_id".to_owned(),
    );

    let rendered = format!("{handle:?}");
    let serialized = serde_json::to_string(&handle)?;

    assert!(rendered.contains(CHANNEL_STREAM_DELIVERY_REDACTION_MARKER));
    assert!(serialized.contains(CHANNEL_STREAM_DELIVERY_REDACTION_MARKER));
    assert!(!rendered.contains("om_raw_provider_draft_id"));
    assert!(!serialized.contains("om_raw_provider_draft_id"));
    Ok(())
}

#[test]
fn stream_capability_is_redaction_safe() -> anyhow::Result<()> {
    let capability = ChannelStreamCapability::supported("feishu.default", 1500, 48);
    let serialized = serde_json::to_string(&capability)?;
    assert!(serialized.contains("channel.stream.supported"));
    assert!(serialized.contains(CHANNEL_STREAM_DELIVERY_REDACTION_MARKER));
    assert!(!serialized.contains("tenant_access_token"));
    assert!(!serialized.contains("app_secret"));
    Ok(())
}

fn feishu_config(adapter_id: &str) -> FeishuChannelConfig {
    let now = OffsetDateTime::now_utc();
    FeishuChannelConfig {
        app_id: None,
        tenant_key: None,
        config_id: FeishuChannelConfigId(Uuid::new_v4()),
        adapter_id: adapter_id.to_owned(),
        tenant_key_summary: "tenant:***ports".to_owned(),
        app_id_summary: "cli_a***ports".to_owned(),
        app_secret_ref: "credential://ports/feishu/app-secret".to_owned(),
        verification_token_ref: "credential://ports/feishu/verification-token".to_owned(),
        encrypt_key_ref: Some("credential://ports/feishu/encrypt-key".to_owned()),
        encrypted_callback_enabled: true,
        bot_user_id_summary: "ou_***ports".to_owned(),
        base_url_host_summary: "open.feishu.cn".to_owned(),
        callback_public_url_summary: "https://agent.example.com/ports/feishu/callback".to_owned(),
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
