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

#[test]
fn invalid_endpoint_or_backoff_is_rejected() {
    let mut config = zen_agent_channeld::config::ChanneldConfig::default();
    config.service.grpc_endpoint = "127.0.0.1:50051".to_owned();
    let error = config.validate().expect_err("endpoint must be rejected");
    assert!(error.to_string().contains("service.grpc_endpoint"));

    let mut config = zen_agent_channeld::config::ChanneldConfig::default();
    config.supervision.initial_backoff_ms = 30_001;
    config.supervision.max_backoff_ms = 30_000;
    let error = config
        .validate()
        .expect_err("backoff ordering must be rejected");
    assert!(error.to_string().contains("initial_backoff_ms"));
}

#[test]
fn invalid_listener_path_adapter_and_batch_are_rejected() {
    let mut config = zen_agent_channeld::config::ChanneldConfig::default();
    config.feishu_webhook.path = "webhook/no-leading-slash".to_owned();
    let error = config.validate().expect_err("path must be rejected");
    assert!(error.to_string().contains("feishu_webhook.path"));

    let mut config = zen_agent_channeld::config::ChanneldConfig::default();
    config.email_poll.adapter_id = "email default".to_owned();
    let error = config.validate().expect_err("adapter id must be rejected");
    assert!(error.to_string().contains("email_poll.adapter_id"));

    let mut config = zen_agent_channeld::config::ChanneldConfig::default();
    config.email_poll.batch_limit = 0;
    let error = config.validate().expect_err("batch limit must be rejected");
    assert!(error.to_string().contains("email_poll.batch_limit"));
}

#[test]
fn health_endpoint_must_be_loopback_when_enabled() {
    let mut config = zen_agent_channeld::config::ChanneldConfig::default();
    config.health.enabled = true;
    config.health.listen_addr = "0.0.0.0:8089".to_owned();
    let error = config
        .validate()
        .expect_err("public health bind must be rejected");
    assert!(error.to_string().contains("health.listen_addr"));

    config.health.listen_addr = "127.0.0.1:8089".to_owned();
    config.validate().expect("loopback health bind is valid");
}

#[test]
fn health_snapshot_is_local_and_redaction_safe() -> anyhow::Result<()> {
    let mut config = zen_agent_channeld::config::ChanneldConfig::default();
    config.health.enabled = true;
    config.health.listen_addr = "127.0.0.1:18089".to_owned();
    config.email_poll.checkpoint_path = Some("state/email.cursor".to_owned());

    let snapshot = zen_agent_channeld::health::ChanneldHealthSnapshot::from_config(&config);
    assert_eq!(snapshot.process, "zen-agent-channeld");
    assert_eq!(snapshot.health_endpoint_kind, "loopback_http");
    assert!(!snapshot.feishu_webhook_enabled);
    assert!(!snapshot.email_poll_enabled);
    assert!(snapshot.health_enabled);
    assert_eq!(snapshot.health_listen_addr, "127.0.0.1:18089");
    assert!(snapshot.email_poll_checkpoint_path_configured);

    let json = snapshot.redacted_json()?;
    for forbidden in [
        "app_secret",
        "verification_token",
        "encrypt_key",
        "tenant_access_token",
        "Bearer ",
        "raw_payload",
        "raw_response",
        "state/email.cursor",
    ] {
        assert!(
            !json.contains(forbidden),
            "health leaked forbidden marker: {forbidden}"
        );
    }
    Ok(())
}

#[test]
fn serve_skeleton_returns_snapshot_when_all_runtime_features_are_disabled() -> anyhow::Result<()> {
    let config = zen_agent_channeld::config::ChanneldConfig::default();
    let snapshot = zen_agent_channeld::run_m1_serve_skeleton(config)?;
    assert_eq!(snapshot.service_connection_state, "not_started");
    assert_eq!(snapshot.listener_state, "not_started");
    assert_eq!(snapshot.poll_state, "not_started");
    assert!(!snapshot.feishu_webhook_enabled);
    assert!(!snapshot.email_poll_enabled);
    assert!(!snapshot.health_enabled);
    Ok(())
}

#[tokio::test]
async fn serve_runtime_accepts_enabled_features_in_m4() -> anyhow::Result<()> {
    let mut config = zen_agent_channeld::config::ChanneldConfig::default();
    let key = format!("CHANNELD_CONFIG_SMOKE_BRIDGE_{}", std::process::id());
    config.service.channel_bridge_secret_ref = Some(format!("env:{key}"));
    config.feishu_webhook.enabled = true;
    config.feishu_webhook.listen_addr = "127.0.0.1:0".to_owned();
    config.email_poll.enabled = true;
    config.health.enabled = true;
    config.health.listen_addr = "127.0.0.1:0".to_owned();

    std::env::set_var(&key, "channeld-config-smoke-bridge-fixture");
    let result = zen_agent_channeld::run_channeld_runtime(config, async {}).await;
    std::env::remove_var(&key);
    let snapshot = result?;

    assert!(snapshot.feishu_webhook_enabled);
    assert!(snapshot.email_poll_enabled);
    assert!(snapshot.health_enabled);
    assert!(snapshot.shutdown_requested);
    Ok(())
}

#[test]
fn channeld_manifest_excludes_runtime_truth_dependencies() -> anyhow::Result<()> {
    let manifest_path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let manifest = std::fs::read_to_string(manifest_path)?;
    assert!(manifest.contains("zen-agent-channel-composition"));
    assert!(manifest.contains("zen-agent-ports"));
    for forbidden in [
        "zen-agent-app",
        "zen-agent-service",
        "zen-agent-llm-bridge",
        "sqlx",
    ] {
        assert!(
            !manifest.contains(forbidden),
            "channeld manifest must not include forbidden dependency: {forbidden}"
        );
    }
    Ok(())
}

#[test]
fn channeld_m2_manifest_allows_proto_but_excludes_runtime_truth_dependencies() -> anyhow::Result<()>
{
    let manifest_path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let manifest = std::fs::read_to_string(manifest_path)?;
    assert!(manifest.contains("zen-agent-proto"));
    assert!(manifest.contains("tonic"));
    for forbidden in [
        "zen-agent-app",
        "zen-agent-service",
        "zen-agent-llm-bridge",
        "sqlx",
    ] {
        assert!(
            !manifest.contains(forbidden),
            "channeld manifest must not include forbidden dependency: {forbidden}"
        );
    }
    Ok(())
}

#[test]
fn channeld_m3_manifest_allows_channel_composition_but_excludes_runtime_truth_dependencies(
) -> anyhow::Result<()> {
    let manifest_path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let manifest = std::fs::read_to_string(manifest_path)?;
    assert!(manifest.contains("zen-agent-channel-composition"));
    assert!(manifest.contains("zen-agent-ports"));
    for forbidden in [
        "zen-agent-app",
        "zen-agent-service",
        "zen-agent-llm-bridge",
        "sqlx",
    ] {
        assert!(
            !manifest.contains(forbidden),
            "channeld manifest must not include forbidden dependency: {forbidden}"
        );
    }
    Ok(())
}

#[test]
fn channeld_m3_dependency_tree_boundary_is_documented_in_manifest() -> anyhow::Result<()> {
    let manifest_path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let manifest = std::fs::read_to_string(manifest_path)?;
    assert!(manifest.contains("zen-agent-channel-composition"));
    assert!(manifest.contains("zen-agent-ports"));
    assert!(manifest.contains("zen-agent-proto"));
    for forbidden in [
        "zen-agent-app",
        "zen-agent-service",
        "zen-agent-llm-bridge",
        "sqlx",
    ] {
        assert!(
            !manifest.contains(forbidden),
            "channeld manifest must not include forbidden dependency: {forbidden}"
        );
    }
    Ok(())
}

#[test]
fn channeld_m4_manifest_still_excludes_runtime_truth_dependencies() -> anyhow::Result<()> {
    let manifest_path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let manifest = std::fs::read_to_string(manifest_path)?;
    assert!(manifest.contains("zen-agent-channel-composition"));
    assert!(manifest.contains("zen-agent-proto"));
    for forbidden in [
        "zen-agent-app",
        "zen-agent-service",
        "zen-agent-llm-bridge",
        "sqlx",
    ] {
        assert!(
            !manifest.contains(forbidden),
            "channeld manifest must not include forbidden dependency: {forbidden}"
        );
    }
    Ok(())
}

#[test]
fn shared_dual_ingress_configuration_is_rejected_or_warned() {
    let warnings = zen_agent_core::validate_single_public_ingress_per_adapter(&[
        zen_agent_core::PublicIngressExposure {
            process: "zen-agent-service".to_owned(),
            adapter_id: "feishu.default".to_owned(),
            route_kind: "legacy_service_http".to_owned(),
            public_enabled: true,
            public_url_summary: Some("https://agent.example.com/feishu/service".to_owned()),
        },
        zen_agent_core::PublicIngressExposure {
            process: "zen-agent-channeld".to_owned(),
            adapter_id: "feishu.default".to_owned(),
            route_kind: "channeld_webhook".to_owned(),
            public_enabled: true,
            public_url_summary: Some("https://agent.example.com/feishu/channeld".to_owned()),
        },
        zen_agent_core::PublicIngressExposure {
            process: "zen-agent-channeld".to_owned(),
            adapter_id: "email.default".to_owned(),
            route_kind: "fixture_email_poll".to_owned(),
            public_enabled: false,
            public_url_summary: None,
        },
    ]);

    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].reason_code, "DUAL_INGRESS_WARNING");
    assert_eq!(warnings[0].adapter_id, "feishu.default");
    assert_eq!(warnings[0].public_route_count, 2);
    let rendered = format!("{warnings:?}");
    assert!(rendered.contains("zen-agent-service"));
    assert!(rendered.contains("zen-agent-channeld"));
    assert!(!rendered.contains("app_secret"));
    assert!(!rendered.contains("verification_token"));
    assert!(!rendered.contains("encrypt_key"));
    assert!(!rendered.contains("tenant_access_token"));
    assert!(!rendered.contains("Bearer "));
    assert!(!rendered.contains("raw_payload"));
    assert!(!rendered.contains("raw_response"));
}

#[test]
fn shared_profile_derives_bot_config_without_login_and_rejects_conflicting_inputs(
) -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(dir.path())?;
    let mut profile: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&layout.service_config_path)?)?;
    profile["bind_address"] = "127.0.0.1:50123".into();
    profile["auth"] = serde_json::json!({"channel_bridge_secret_ref":"env:T22_BRIDGE"});
    profile["feishu"] = serde_json::json!({"app_id":"cli_app","tenant_key":"tenant-a","app_secret_ref":"env:T22_SECRET_NOT_READ","verification_token_ref":"env:T22_TOKEN_NOT_READ","callback_public_url":"https://example.test/feishu/events"});
    std::fs::write(&layout.service_config_path, serde_json::to_vec(&profile)?)?;
    let config =
        zen_agent_channeld::config::load_channeld_config_inputs(None, Some(&layout.profile_dir))?;
    assert!(config.feishu_webhook.enabled);
    assert_eq!(config.service.grpc_endpoint, "http://127.0.0.1:50123");
    assert_eq!(
        config.service.channel_bridge_secret_ref.as_deref(),
        Some("env:T22_BRIDGE")
    );
    assert_eq!(config.feishu_webhook.path, "/feishu/events");
    assert_eq!(config.feishu_webhook.adapter_id, "feishu.default");
    let summary = serde_json::to_string(&config.redacted_summary())?;
    assert!(!summary.contains("T22_SECRET_NOT_READ"));
    assert!(zen_agent_channeld::config::load_channeld_config_inputs(
        Some(&dir.path().join("legacy.toml")),
        Some(&layout.profile_dir)
    )
    .is_err());
    profile["feishu"]
        .as_object_mut()
        .unwrap()
        .remove("tenant_key");
    std::fs::write(&layout.service_config_path, serde_json::to_vec(&profile)?)?;
    let error =
        zen_agent_channeld::config::load_channeld_config_inputs(None, Some(&layout.profile_dir))
            .unwrap_err();
    assert!(format!("{error:#}").contains("tenant_key"));
    Ok(())
}
