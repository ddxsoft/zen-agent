#[test]
fn channeld_package_smoke_compiles() {
    assert_eq!(zen_agent_channeld::package_name(), "zen-agent-channeld");
}

#[test]
fn defaults_disable_all_listeners_and_pollers() -> anyhow::Result<()> {
    let config = zen_agent_channeld::config::ChanneldConfig::default();

    assert_eq!(config.service.grpc_endpoint, "http://127.0.0.1:50051");
    assert_eq!(config.service.connect_timeout_ms, 3_000);
    assert_eq!(config.service.request_timeout_ms, 10_000);

    assert!(!config.feishu_webhook.enabled);
    assert_eq!(config.feishu_webhook.listen_addr, "127.0.0.1:8088");
    assert_eq!(config.feishu_webhook.adapter_id, "feishu.default");
    assert_eq!(config.feishu_webhook.path, "/webhook/feishu");

    assert!(!config.email_poll.enabled);
    assert_eq!(config.email_poll.adapter_id, "email.default");
    assert_eq!(config.email_poll.interval_ms, 5_000);
    assert_eq!(config.email_poll.batch_limit, 20);
    assert!(config.email_poll.checkpoint_path.is_none());

    assert!(!config.health.enabled);
    assert_eq!(config.health.listen_addr, "127.0.0.1:8089");

    assert_eq!(config.supervision.initial_backoff_ms, 250);
    assert_eq!(config.supervision.max_backoff_ms, 30_000);
    assert_eq!(config.supervision.health_log_interval_ms, 30_000);
    config.validate()?;
    Ok(())
}

#[test]
fn toml_config_overrides_defaults() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("channeld.toml");
    std::fs::write(
        &path,
        r#"
[service]
grpc_endpoint = "http://127.0.0.1:50100"
connect_timeout_ms = 1500
request_timeout_ms = 7000

[feishu_webhook]
enabled = true
listen_addr = "127.0.0.1:18088"
adapter_id = "feishu.ops"
path = "/webhook/ops"

[email_poll]
enabled = true
adapter_id = "email.ops"
interval_ms = 9000
batch_limit = 7
checkpoint_path = "state/email.cursor"

[health]
enabled = true
listen_addr = "127.0.0.1:18089"

[supervision]
initial_backoff_ms = 500
max_backoff_ms = 12000
health_log_interval_ms = 45000
"#,
    )?;

    let config = zen_agent_channeld::config::load_channeld_config(Some(&path))?;
    assert_eq!(config.service.grpc_endpoint, "http://127.0.0.1:50100");
    assert!(config.feishu_webhook.enabled);
    assert_eq!(config.feishu_webhook.adapter_id, "feishu.ops");
    assert!(config.email_poll.enabled);
    assert_eq!(config.email_poll.batch_limit, 7);
    assert_eq!(
        config.email_poll.checkpoint_path.as_deref(),
        Some("state/email.cursor")
    );
    assert!(config.health.enabled);
    config.validate()?;
    Ok(())
}
