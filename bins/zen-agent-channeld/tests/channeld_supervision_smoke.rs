use zen_agent_channeld::config::{ChanneldConfig, SupervisionConfig};
use zen_agent_channeld::health::ChanneldHealthSnapshot;
use zen_agent_channeld::supervision::{
    snapshot_from_runtime, BackoffPolicy, ChanneldRuntimeState,
};

#[test]
fn reconnect_backoff_is_bounded() {
    let policy = BackoffPolicy::from_config(&SupervisionConfig {
        initial_backoff_ms: 250,
        max_backoff_ms: 30_000,
        health_log_interval_ms: 30_000,
    });

    assert_eq!(policy.next_backoff_ms(0), 250);
    assert_eq!(policy.next_backoff_ms(1), 500);
    assert_eq!(policy.next_backoff_ms(7), 30_000);
}

#[test]
fn health_snapshot_reports_runtime_state_without_secret_material() -> anyhow::Result<()> {
    let config = ChanneldConfig::default();
    let state = ChanneldRuntimeState {
        service_connection_state: "connected".to_owned(),
        listener_state: "running".to_owned(),
        poll_state: "backing_off".to_owned(),
        last_error_reason_code: Some("channeld.service.unavailable".to_owned()),
        email_checkpoint_cursor_summary: Some("cursor:***mail-2".to_owned()),
        shutdown_requested: false,
    };

    let snapshot: ChanneldHealthSnapshot = snapshot_from_runtime(&config, &state);
    assert_eq!(snapshot.service_connection_state, "connected");
    assert_eq!(snapshot.listener_state, "running");
    assert_eq!(snapshot.poll_state, "backing_off");
    assert_eq!(
        snapshot.last_error_reason_code.as_deref(),
        Some("channeld.service.unavailable")
    );

    let json = snapshot.redacted_json()?;
    for forbidden in [
        "app_secret",
        "verification_token",
        "encrypt_key",
        "tenant_access_token",
        "Bearer ",
        "raw_payload",
        "raw_response",
        "hello from fixture email transport",
    ] {
        assert!(!json.contains(forbidden));
    }
    Ok(())
}

#[tokio::test]
async fn reconnect_backoff_and_shutdown_are_bounded() -> anyhow::Result<()> {
    let mut config = ChanneldConfig::default();
    config.email_poll.enabled = true;
    config.email_poll.interval_ms = 50;
    config.service.grpc_endpoint = "http://127.0.0.1:9".to_owned();
    config.service.connect_timeout_ms = 50;
    config.service.request_timeout_ms = 50;

    let snapshot = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        zen_agent_channeld::run_channeld_runtime(config, async {}),
    )
    .await??;

    assert!(snapshot.shutdown_requested);
    assert_ne!(snapshot.poll_state, "not_started");
    Ok(())
}
