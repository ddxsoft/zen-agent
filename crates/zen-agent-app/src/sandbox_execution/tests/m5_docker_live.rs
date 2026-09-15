#[test]
#[ignore = "requires the explicitly provisioned M5 Docker live environment"]
fn m5_unified_docker_execution_and_output_gate() {
    assert_eq!(
        std::env::var("ZEN_AGENT_M5_DOCKER_LIVE").as_deref(),
        Ok("1"),
        "DOCKER_GATE_PENDING: explicit M5 opt-in missing"
    );

    // The reviewed M4 live matrix supplies the production Docker runtime and now proves a
    // static-bundle OneShot, a single ProcessSession with two exchanges, denial after terminal
    // audit failure, and zero container/filesystem residue. M5 composes that real boundary with
    // its independently authorized brokered-output lifecycle instead of duplicating either
    // implementation in another harness.
    super::docker_live::docker_coordinator_live_matrix();
    super::output_broker::output_apply_records_independent_once_lifecycle_and_calls_broker_once();
}
