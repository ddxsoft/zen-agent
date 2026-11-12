use async_trait::async_trait;
use std::sync::Arc;
use time::OffsetDateTime;
use zen_agent_channel_composition::ChannelTransportRegistry;
use zen_agent_domain::{FeishuChannelReadinessState, FeishuChannelReasonCode};
use zen_agent_ports::{
    ChannelCheckHandle, ChannelInboundHandle, ChannelOutboundHandle, ChannelStreamHandle,
    ChannelTransportRegistryPort, FeishuOutboundTransportPort, FeishuSendTextRequest,
    FeishuSendTextResult, FeishuTransportCheckRequest, FeishuTransportCheckResult,
};

#[derive(Clone, Default)]
struct NoopFeishuTransport;

#[async_trait]
impl FeishuOutboundTransportPort for NoopFeishuTransport {
    async fn check_transport(
        &self,
        request: FeishuTransportCheckRequest,
    ) -> anyhow::Result<FeishuTransportCheckResult> {
        Ok(FeishuTransportCheckResult {
            adapter_id: request.adapter_id,
            state: FeishuChannelReadinessState::Ready,
            reason_code: FeishuChannelReasonCode::DeliveryReady,
            endpoint_host_summary: "open.feishu.cn".to_owned(),
            credential_ref_summary: vec!["app secret ref:present".to_owned()],
            trust_posture: "allowed".to_owned(),
            network_egress_posture: "allowed".to_owned(),
            redaction_marker: "redacted:feishu-transport-check:v1".to_owned(),
            message: Some("ready".to_owned()),
            checked_at: request.checked_at,
        })
    }

    async fn send_text(
        &self,
        request: FeishuSendTextRequest,
    ) -> anyhow::Result<FeishuSendTextResult> {
        Ok(FeishuSendTextResult {
            adapter_id: request.adapter_id,
            state: FeishuChannelReadinessState::Ready,
            reason_code: FeishuChannelReasonCode::DeliveryReady,
            retryable: false,
            provider_message_id_summary: Some("om:***sent".to_owned()),
            adapter_payload_hash:
                "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_owned(),
            redaction_marker: "redacted:feishu-send-text:v1".to_owned(),
            message: Some("sent".to_owned()),
        })
    }
}

#[tokio::test]
async fn shared_registry_resolves_email_adapter_inbound_outbound_and_check() -> anyhow::Result<()> {
    let registry = ChannelTransportRegistry::default();
    let adapter = registry.resolve_adapter("email.default").await?;
    assert_eq!(adapter.test_channel().await?.adapter_id, "email.default");

    let inbound = registry
        .resolve_inbound_transport("email.default")
        .await?
        .expect("email inbound");
    let ChannelInboundHandle::ChannelTransport(transport) = inbound;
    let batch = transport.poll_inbound(None).await?;
    assert_eq!(batch.adapter_id, "email.default");
    assert_eq!(batch.messages.len(), 1);

    let outbound = registry
        .resolve_outbound_transport("email.default")
        .await?
        .expect("email outbound");
    match outbound {
        ChannelOutboundHandle::ChannelTransport(transport) => {
            assert_eq!(transport.test_transport().await?.status, "PILOT_READY");
        }
        ChannelOutboundHandle::Feishu(_) => panic!("email must not resolve Feishu outbound"),
    }

    let check = registry
        .resolve_check_transport("email.default")
        .await?
        .expect("email check");
    match check {
        ChannelCheckHandle::ChannelTransport(transport) => {
            assert_eq!(
                transport.test_transport().await?.adapter_id,
                "email.default"
            );
        }
        ChannelCheckHandle::Feishu(_) => panic!("email must not resolve Feishu check"),
    }
    Ok(())
}

#[tokio::test]
async fn shared_registry_resolves_feishu_adapter_and_outbound_without_inbound_poll(
) -> anyhow::Result<()> {
    let registry = ChannelTransportRegistry::default()
        .with_feishu_outbound_for_test(Arc::new(NoopFeishuTransport));
    let adapter = registry.resolve_adapter("feishu.default").await?;
    assert_eq!(adapter.test_channel().await?.adapter_id, "feishu.default");
    assert!(registry
        .resolve_inbound_transport("feishu.default")
        .await?
        .is_none());

    let check = registry
        .resolve_check_transport("feishu.default")
        .await?
        .expect("feishu check");
    match check {
        ChannelCheckHandle::Feishu(transport) => {
            let result = transport
                .check_transport(FeishuTransportCheckRequest {
                    adapter_id: "feishu.default".to_owned(),
                    config: feishu_config("feishu.default"),
                    checked_at: OffsetDateTime::now_utc(),
                    timeout_ms: 1_000,
                })
                .await?;
            assert_eq!(result.reason_code.as_str(), "channel.feishu.delivery.ready");
        }
        ChannelCheckHandle::ChannelTransport(_) => panic!("feishu must resolve Feishu check"),
    }
    Ok(())
}

#[tokio::test]
async fn shared_registry_returns_stable_redacted_reason_for_unknown_adapter() -> anyhow::Result<()>
{
    let registry = ChannelTransportRegistry::default();
    let error = match registry.resolve_adapter("unknown.default").await {
        Ok(_) => panic!("unknown adapter must fail"),
        Err(error) => error,
    };
    assert!(error
        .to_string()
        .contains("channel.registry.adapter_unsupported"));

    let diagnostic = registry.diagnose_adapter("unknown.default").await?;
    assert_eq!(diagnostic.adapter_resolved, false);
    assert_eq!(
        diagnostic.reason_code,
        "channel.registry.adapter_unsupported"
    );
    assert_eq!(
        diagnostic.redaction_marker,
        "redacted:channel-transport-registry:v1"
    );
    Ok(())
}

#[tokio::test]
async fn shared_registry_resolves_real_feishu_stream_transport_when_enabled() -> anyhow::Result<()>
{
    let registry = ChannelTransportRegistry::default();
    let capability = registry.stream_capability("feishu.default").await?;
    assert!(capability.supported);
    assert_eq!(capability.reason_code, "channel.stream.supported");

    let stream = registry
        .resolve_stream_transport("feishu.default")
        .await?
        .expect("feishu stream transport");
    match stream {
        ChannelStreamHandle::StreamDelivery(_) => {}
    }
    Ok(())
}

#[tokio::test]
async fn shared_registry_reports_email_stream_unsupported() -> anyhow::Result<()> {
    let registry = ChannelTransportRegistry::default();
    assert!(registry
        .resolve_stream_transport("email.default")
        .await?
        .is_none());
    let capability = registry.stream_capability("email.default").await?;
    assert!(!capability.supported);
    assert_eq!(capability.reason_code, "channel.stream.unsupported_adapter");
    Ok(())
}

#[test]
fn shared_registry_production_module_does_not_depend_on_test_scripted_feishu_client(
) -> anyhow::Result<()> {
    let source = std::fs::read_to_string(
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/registry.rs"),
    )?;
    assert!(!source.contains("ScriptedFeishuHttpClient"));
    assert!(!source.contains("StaticFeishuOutboundSecretResolver"));
    assert!(source.contains("BoundedFeishuHttpClient"));
    assert!(source.contains("EnvFeishuOutboundSecretResolver"));
    Ok(())
}

fn feishu_config(adapter_id: &str) -> zen_agent_domain::FeishuChannelConfig {
    use uuid::Uuid;
    use zen_agent_domain::{
        FeishuCallbackEventMode, FeishuChannelConfigId, FeishuChannelReadinessState,
        FeishuChannelReasonCode,
    };
    let now = OffsetDateTime::now_utc();
    zen_agent_domain::FeishuChannelConfig {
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
