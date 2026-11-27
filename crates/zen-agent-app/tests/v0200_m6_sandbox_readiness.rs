use zen_agent_app::{build_sandbox_readiness_check_for_test, SandboxReadinessInput};

fn ready_input() -> SandboxReadinessInput {
    SandboxReadinessInput {
        configured: true,
        backend: "docker".to_owned(),
        backend_state: "ready".to_owned(),
        backend_reason: None,
        capability_state: "resolved".to_owned(),
        attestation: Some("sha256:attestation".to_owned()),
        authority_store_state: "ready".to_owned(),
        authority_schema: "v0.20.0-m6".to_owned(),
        runtime_epoch: Some(7),
        audit_breaker_state: "closed".to_owned(),
        unresolved_incidents: Some(0),
        image_state: "available".to_owned(),
        image_digest: Some(format!("sha256:{}", "a".repeat(64))),
        docker_cli_state: "ready".to_owned(),
        docker_daemon_state: "ready".to_owned(),
        output_broker_state: "ready".to_owned(),
        startup_recovery_state: "complete".to_owned(),
        startup_more_work: Some(false),
        blocking_reasons: Vec::new(),
    }
}

#[test]
fn ready_provider_reports_bounded_observation_without_side_effects() {
    let check = build_sandbox_readiness_check_for_test(ready_input());
    assert_eq!(check.check_id, "sandbox.execution");
    assert_eq!(check.category, "sandbox");
    assert_eq!(check.state, "ready");
    assert_eq!(check.reason_code, "readiness.sandbox.ready");
    assert_eq!(check.next_action, None);

    let evidence: serde_json::Value = serde_json::from_str(&check.evidence_json).unwrap();
    assert_eq!(evidence["backend"], "docker");
    assert_eq!(evidence["authority_schema"], "v0.20.0-m6");
    assert_eq!(evidence["runtime_epoch"], 7);
    assert_eq!(evidence["startup_recovery_state"], "complete");
    assert_eq!(evidence["side_effects"], "none");
    assert!(evidence.get("repair_attempted").is_none());
}

#[test]
fn configured_provider_without_bridge_retains_each_operational_failure() {
    for (field, reason) in [
        ("backend_state", "readiness.sandbox.backend_unavailable"),
        (
            "authority_store_state",
            "readiness.sandbox.authority_unavailable",
        ),
        ("image_state", "readiness.sandbox.image_stale"),
        (
            "docker_cli_state",
            "readiness.sandbox.docker_cli_unavailable",
        ),
        (
            "docker_daemon_state",
            "readiness.sandbox.docker_daemon_unavailable",
        ),
        (
            "output_broker_state",
            "readiness.sandbox.output_broker_unavailable",
        ),
        (
            "startup_recovery_state",
            "readiness.sandbox.startup_recovery_incomplete",
        ),
    ] {
        let mut input = ready_input();
        match field {
            "backend_state" => input.backend_state = "unavailable".to_owned(),
            "authority_store_state" => input.authority_store_state = "unavailable".to_owned(),
            "image_state" => input.image_state = "stale".to_owned(),
            "docker_cli_state" => input.docker_cli_state = "unavailable".to_owned(),
            "docker_daemon_state" => input.docker_daemon_state = "unavailable".to_owned(),
            "output_broker_state" => input.output_broker_state = "unavailable".to_owned(),
            "startup_recovery_state" => {
                input.startup_recovery_state = "incomplete".to_owned();
                input.startup_more_work = Some(true);
            }
            _ => unreachable!(),
        }
        input.attestation = None;
        let check = build_sandbox_readiness_check_for_test(input);
        assert_eq!(check.state, "blocked", "field={field}");
        assert_eq!(check.reason_code, reason, "field={field}");
        assert!(check.evidence_json.contains(reason), "field={field}");
    }
}

#[test]
fn unknown_required_fact_and_open_audit_breaker_fail_closed() {
    let mut unknown = ready_input();
    unknown.runtime_epoch = None;
    let unknown = build_sandbox_readiness_check_for_test(unknown);
    assert_eq!(unknown.state, "blocked");
    assert_eq!(
        unknown.reason_code,
        "readiness.sandbox.required_fact_unknown"
    );

    let mut open = ready_input();
    open.audit_breaker_state = "open".to_owned();
    open.unresolved_incidents = Some(2);
    let open = build_sandbox_readiness_check_for_test(open);
    assert_eq!(open.state, "blocked");
    assert_eq!(open.reason_code, "readiness.sandbox.audit_breaker_open");
    assert!(open.evidence_json.contains("\"unresolved_incidents\":2"));

    let mut stale_epoch = ready_input();
    stale_epoch.authority_schema = "v0.20.0-m5".to_owned();
    let stale_epoch = build_sandbox_readiness_check_for_test(stale_epoch);
    assert_eq!(stale_epoch.state, "blocked");
    assert_eq!(
        stale_epoch.reason_code,
        "readiness.sandbox.authority_schema_mismatch"
    );

    let mut retained_failure = ready_input();
    retained_failure
        .blocking_reasons
        .push("readiness.sandbox.cli_identity_changed".to_owned());
    let retained_failure = build_sandbox_readiness_check_for_test(retained_failure);
    assert_eq!(retained_failure.state, "blocked");
    assert_eq!(
        retained_failure.reason_code,
        "readiness.sandbox.prerequisite_blocked"
    );
}

fn native_ready_input() -> SandboxReadinessInput {
    SandboxReadinessInput {
        configured: true,
        backend: "windows_native".to_owned(),
        backend_state: "ready".to_owned(),
        backend_reason: None,
        capability_state: "resolved".to_owned(),
        attestation: Some("sha256:attestation".to_owned()),
        authority_store_state: "ready".to_owned(),
        authority_schema: "v0.20.0-m6".to_owned(),
        runtime_epoch: Some(0),
        audit_breaker_state: "closed".to_owned(),
        unresolved_incidents: Some(0),
        image_state: "not_applicable".to_owned(),
        image_digest: None,
        docker_cli_state: "not_required".to_owned(),
        docker_daemon_state: "not_required".to_owned(),
        output_broker_state: "not_applicable".to_owned(),
        startup_recovery_state: "complete".to_owned(),
        startup_more_work: Some(false),
        blocking_reasons: Vec::new(),
    }
}

#[test]
fn native_backend_reports_ready_when_docker_only_facts_are_not_applicable() {
    let check = build_sandbox_readiness_check_for_test(native_ready_input());
    assert_eq!(check.state, "ready");
    assert_eq!(check.reason_code, "readiness.sandbox.ready");
    assert_eq!(check.next_action, None);

    let evidence: serde_json::Value = serde_json::from_str(&check.evidence_json).unwrap();
    assert_eq!(evidence["backend"], "windows_native");
    assert_eq!(evidence["blocking_reasons"], serde_json::json!([]));
}

#[test]
fn docker_backend_still_requires_image_identity_and_docker_prerequisites() {
    let mut docker = ready_input();
    docker.image_state = "unknown".to_owned();
    docker.image_digest = None;
    let docker = build_sandbox_readiness_check_for_test(docker);
    assert_eq!(docker.state, "blocked");
    assert_eq!(
        docker.reason_code,
        "readiness.sandbox.required_fact_unknown"
    );

    let mut native = native_ready_input();
    native.docker_cli_state = "unknown".to_owned();
    let native = build_sandbox_readiness_check_for_test(native);
    assert_eq!(native.state, "blocked");
    assert_eq!(
        native.reason_code,
        "readiness.sandbox.required_fact_unknown"
    );
}

#[test]
fn disabled_provider_is_observable_but_does_not_claim_backend_readiness() {
    let check = build_sandbox_readiness_check_for_test(SandboxReadinessInput::default());
    assert_eq!(check.state, "warning");
    assert_eq!(check.reason_code, "readiness.sandbox.not_configured");
    assert!(check.evidence_json.contains("\"configured\":false"));
    assert!(!check.evidence_json.contains("sha256:attestation"));
}

#[tokio::test]
async fn runtime_readiness_always_contains_the_sandbox_provider_check() -> anyhow::Result<()> {
    let app = zen_agent_app::RuntimeBuilder::sqlite_defaults()
        .build()
        .await?;
    let snapshot = app
        .get_readiness(zen_agent_app::ReadinessRequest::default())
        .await?;
    let check = snapshot
        .checks
        .iter()
        .find(|check| check.check_id == "sandbox.execution")
        .expect("always-present sandbox readiness provider");
    assert_eq!(check.state, "warning");
    assert_eq!(check.reason_code, "readiness.sandbox.not_configured");
    Ok(())
}
