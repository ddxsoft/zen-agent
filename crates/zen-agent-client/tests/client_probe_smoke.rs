#[test]
fn client_package_smoke_compiles() {
    assert_eq!(zen_agent_client::crate_name(), "zen-agent-client");
    assert_eq!(
        zen_agent_client::DEFAULT_PROBE_TIMEOUT,
        std::time::Duration::from_millis(200)
    );
}
