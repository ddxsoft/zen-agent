use zen_agent_channeld::registry::build_channeld_channel_registry;
use zen_agent_ports::{ChannelInboundHandle, ChannelTransportRegistryPort};

#[tokio::test]
async fn channeld_resolves_email_inbound_via_shared_registry() -> anyhow::Result<()> {
    let registry = build_channeld_channel_registry();
    let inbound = registry
        .resolve_inbound_transport("email.default")
        .await?
        .expect("email inbound slot");
    let ChannelInboundHandle::ChannelTransport(transport) = inbound;
    let batch = transport.poll_inbound(None).await?;
    assert_eq!(batch.adapter_id, "email.default");
    assert_eq!(batch.messages.len(), 1);
    assert_eq!(batch.next_cursor.as_deref(), Some("fixture-mail-2"));
    Ok(())
}

#[test]
fn channeld_does_not_construct_adapters_directly() -> anyhow::Result<()> {
    let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut combined = String::new();
    for relative in [
        "src/lib.rs",
        "src/registry.rs",
        "src/email_poll.rs",
        "src/feishu_webhook.rs",
        "src/supervision.rs",
    ] {
        combined.push_str(&std::fs::read_to_string(manifest_dir.join(relative))?);
    }
    assert!(!combined.contains("EmailChannelAdapter::new"));
    assert!(!combined.contains("FeishuChannelAdapter::new"));
    assert!(!combined.contains("FeishuOutboundTransport::new"));
    assert!(!combined.contains("ScriptedFeishuHttpClient::new"));
    assert!(combined.contains("ChannelTransportRegistry::default"));
    Ok(())
}
