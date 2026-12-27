mod support;
use async_trait::async_trait;
use std::fs;
use std::sync::{Arc, Mutex};
use zen_agent_cli::doctor::{
    inspect_local_checks_for_test, render_doctor_human, render_doctor_json, DoctorCheckResult,
    DoctorCheckStatus, DoctorReport,
};
use zen_agent_cli::doctor::{DoctorBackend, DoctorOptions};
use zen_agent_client::{
    ClientError, KnowledgeBackendSnapshot, KnowledgeCapabilitiesSnapshot, KnowledgeCheckSnapshot,
    KnowledgeListSnapshot, KnowledgeValidationSnapshot, LocalProfileLayout,
    McpServerCheckEvidenceSnapshot, McpServerOperatorSnapshot, ProviderStatusSnapshot,
    ReadinessCheckSnapshot, ReadinessSnapshot, ReadinessSummarySnapshot,
};

fn sample_report() -> DoctorReport {
    DoctorReport::from_checks(
        vec![
            DoctorCheckResult::pass("service_probe", "service reachable"),
            DoctorCheckResult::warn(
                "mcp_aggregate",
                "1 of 2 enabled MCP servers failed",
                "Inspect the failed server with `zen mcp inspect <server-id>`.",
            ),
        ],
        false,
    )
}

#[test]
fn doctor_human_output_uses_stable_status_and_remediation() {
    let rendered = render_doctor_human(&sample_report());
    assert!(rendered.contains("[PASS] service_probe: service reachable"));
    assert!(rendered.contains("[WARN] mcp_aggregate:"));
    assert!(rendered.contains("remediation:"));
}

#[test]
fn doctor_json_output_is_valid() -> anyhow::Result<()> {
    let value: serde_json::Value = serde_json::from_str(&render_doctor_json(&sample_report())?)?;
    assert_eq!(value["ok"], true);
    assert_eq!(value["exit_code"], 0);
    assert_eq!(value["checks"][0]["name"], "service_probe");
    assert_eq!(value["checks"][1]["status"], "warn");
    Ok(())
}

#[test]
fn doctor_provider_policy_reports_algorithm_and_unsafe_passthrough() {
    let check = zen_agent_cli::doctor::classify_provider_tool_name_policy_for_test(
        "anthropic_compatible",
        "passthrough",
        "passthrough",
    );
    assert_eq!(check.status, DoctorCheckStatus::Warn);
    assert!(check.message.contains("configured=passthrough"));
    assert!(check.message.contains("effective=passthrough"));
    assert!(check.message.contains("algorithm=provider_safe_v1"));
}

#[test]
fn doctor_report_exit_codes_are_stable() {
    let ordinary = DoctorReport::from_checks(
        vec![DoctorCheckResult::fail(
            "profile_dir",
            "missing",
            "Create the directory.",
        )],
        false,
    );
    let unreachable = DoctorReport::from_checks(
        vec![DoctorCheckResult::fail(
            "service_probe",
            "unreachable",
            "Start the service.",
        )],
        true,
    );
    assert_eq!(ordinary.exit_code, 1);
    assert_eq!(unreachable.exit_code, 2);
}
#[test]
fn doctor_local_checks_accept_readable_profile_and_absent_config() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let profile = temp.path().join("profile");
    fs::create_dir_all(&profile)?;
    let checks = inspect_local_checks_for_test(profile, None);
    assert_eq!(checks[0].name, "profile_dir");
    assert_eq!(checks[0].status, DoctorCheckStatus::Pass);
    assert_eq!(checks[1].name, "client_config");
    assert_eq!(checks[1].status, DoctorCheckStatus::Pass);
    Ok(())
}

#[test]
fn doctor_local_checks_reject_missing_profile_and_invalid_config() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let profile = temp.path().join("profile");
    fs::create_dir_all(&profile)?;
    let layout = LocalProfileLayout::from_profile_dir(&profile);
    fs::write(&layout.client_config_path, "{not json")?;
    let checks = inspect_local_checks_for_test(profile.clone(), None);
    assert_eq!(checks[1].status, DoctorCheckStatus::Fail);
    fs::remove_dir_all(&profile)?;
    let missing = inspect_local_checks_for_test(profile, None);
    assert_eq!(missing[0].status, DoctorCheckStatus::Fail);
    Ok(())
}

#[test]
fn explicit_endpoint_remains_usable_when_client_config_is_invalid() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = LocalProfileLayout::from_profile_dir(temp.path().join("profile"));
    fs::create_dir_all(&layout.profile_dir)?;
    fs::write(&layout.client_config_path, "{not json")?;
    let endpoint = zen_agent_cli::doctor::resolve_doctor_endpoint_for_test(
        Some("http://127.0.0.1:61234".to_owned()),
        layout.profile_dir,
    );
    assert_eq!(endpoint.as_deref(), Some("http://127.0.0.1:61234"));
    Ok(())
}

fn run_in_endpoint_test_process(test_name: &str, endpoint: Option<&str>) -> bool {
    const CHILD_TEST: &str = "ZEN_AGENT_ENDPOINT_TEST_CHILD";
    if std::env::var(CHILD_TEST).as_deref() == Ok(test_name) {
        return false;
    }

    // Configure only the child: other tests may read the process environment concurrently.
    let mut command = std::process::Command::new(std::env::current_exe().expect("test executable"));
    command
        .args(["--exact", test_name, "--test-threads=1", "--nocapture"])
        .env(CHILD_TEST, test_name);
    match endpoint {
        Some(endpoint) => command.env("ZEN_AGENT_ENDPOINT", endpoint),
        None => command.env_remove("ZEN_AGENT_ENDPOINT"),
    };
    let output = command.output().expect("run isolated endpoint test");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("test result: ok. 1 passed;"),
        "isolated test {test_name} failed or was not discovered: {}\n{stdout}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr),
    );
    true
}

#[test]
fn doctor_local_checks_accept_whitespace_and_configured_client_json() -> anyhow::Result<()> {
    if run_in_endpoint_test_process(
        "doctor_local_checks_accept_whitespace_and_configured_client_json",
        None,
    ) {
        return Ok(());
    }
    let temp = tempfile::tempdir()?;
    let layout = LocalProfileLayout::from_profile_dir(temp.path().join("profile"));
    fs::create_dir_all(&layout.profile_dir)?;

    fs::write(&layout.client_config_path, "  \n\t ")?;
    let whitespace_checks = inspect_local_checks_for_test(layout.profile_dir.clone(), None);
    assert_eq!(whitespace_checks[0].status, DoctorCheckStatus::Pass);
    assert_eq!(whitespace_checks[1].status, DoctorCheckStatus::Pass);
    let default_endpoint =
        zen_agent_cli::doctor::resolve_doctor_endpoint_for_test(None, layout.profile_dir.clone());
    assert_eq!(default_endpoint.as_deref(), Some("http://127.0.0.1:50051"));

    fs::write(
        &layout.client_config_path,
        r#"{"service_endpoint":"http://127.0.0.1:61333"}"#,
    )?;
    let configured_checks = inspect_local_checks_for_test(layout.profile_dir.clone(), None);
    assert_eq!(configured_checks[1].status, DoctorCheckStatus::Pass);
    let configured_endpoint =
        zen_agent_cli::doctor::resolve_doctor_endpoint_for_test(None, layout.profile_dir);
    assert_eq!(
        configured_endpoint.as_deref(),
        Some("http://127.0.0.1:61333")
    );
    Ok(())
}

#[test]
fn doctor_endpoint_prefers_explicit_then_environment_over_client_config() -> anyhow::Result<()> {
    const ENV_ENDPOINT: &str = "http://127.0.0.1:61334";
    if run_in_endpoint_test_process(
        "doctor_endpoint_prefers_explicit_then_environment_over_client_config",
        Some(ENV_ENDPOINT),
    ) {
        return Ok(());
    }
    let temp = tempfile::tempdir()?;
    let layout = LocalProfileLayout::from_profile_dir(temp.path());
    fs::write(
        &layout.client_config_path,
        r#"{"service_endpoint":"http://127.0.0.1:61333"}"#,
    )?;
    assert_eq!(
        zen_agent_cli::doctor::resolve_doctor_endpoint_for_test(None, layout.profile_dir.clone())
            .as_deref(),
        Some(ENV_ENDPOINT),
    );
    fs::write(&layout.client_config_path, "{invalid json")?;
    assert_eq!(
        zen_agent_cli::doctor::resolve_doctor_endpoint_for_test(None, layout.profile_dir.clone())
            .as_deref(),
        Some(ENV_ENDPOINT),
    );
    assert_eq!(
        zen_agent_cli::doctor::resolve_doctor_endpoint_for_test(
            Some("http://127.0.0.1:61335".to_owned()),
            layout.profile_dir,
        )
        .as_deref(),
        Some("http://127.0.0.1:61335"),
    );
    Ok(())
}

#[derive(Clone)]
struct ScriptedDoctorBackend {
    probe: Result<(), ClientError>,
    readiness: Result<ReadinessSnapshot, ClientError>,
    mcp: Result<Vec<McpServerOperatorSnapshot>, ClientError>,
    knowledge: Result<KnowledgeListSnapshot, ClientError>,
    provider: Result<ProviderStatusSnapshot, ClientError>,
    calls: Arc<Mutex<Vec<&'static str>>>,
}

#[async_trait]
impl DoctorBackend for ScriptedDoctorBackend {
    async fn probe(&self, _endpoint: &str) -> Result<(), ClientError> {
        self.calls.lock().unwrap().push("probe");
        self.probe.clone()
    }

    async fn readiness(&self, _endpoint: &str) -> Result<ReadinessSnapshot, ClientError> {
        self.calls.lock().unwrap().push("readiness");
        self.readiness.clone()
    }

    async fn provider_status(
        &self,
        _endpoint: &str,
    ) -> Result<ProviderStatusSnapshot, ClientError> {
        self.calls.lock().unwrap().push("provider");
        self.provider.clone()
    }

    async fn mcp_servers(
        &self,
        _endpoint: &str,
    ) -> Result<Vec<McpServerOperatorSnapshot>, ClientError> {
        self.calls.lock().unwrap().push("mcp");
        self.mcp.clone()
    }

    async fn knowledge_backends(
        &self,
        _endpoint: &str,
    ) -> Result<KnowledgeListSnapshot, ClientError> {
        self.calls.lock().unwrap().push("knowledge");
        self.knowledge.clone()
    }
}

fn ready_snapshot() -> ReadinessSnapshot {
    ReadinessSnapshot {
        snapshot_id: "doctor-ready".to_owned(),
        generated_at: "2026-07-13T00:00:00Z".to_owned(),
        workspace_id: "default".to_owned(),
        session_id: None,
        overall_state: "ready".to_owned(),
        checks: Vec::new(),
        summary: ReadinessSummarySnapshot {
            ready_count: 1,
            warning_count: 0,
            blocked_count: 0,
        },
        next_actions: Vec::new(),
        side_effects: "none".to_owned(),
    }
}

fn blocked_snapshot() -> ReadinessSnapshot {
    ReadinessSnapshot {
        overall_state: "blocked".to_owned(),
        summary: ReadinessSummarySnapshot {
            ready_count: 0,
            warning_count: 0,
            blocked_count: 1,
        },
        next_actions: vec!["Configure a ready provider profile.".to_owned()],
        ..ready_snapshot()
    }
}

fn mcp_server(server_id: &str, runtime_state: &str) -> McpServerOperatorSnapshot {
    McpServerOperatorSnapshot {
        server_id: server_id.to_owned(),
        display_name: server_id.to_owned(),
        enabled: true,
        transport: "stdio".to_owned(),
        endpoint_summary: "local stdio".to_owned(),
        network_egress_posture: "none".to_owned(),
        tls_policy: "not_applicable".to_owned(),
        runtime_state: runtime_state.to_owned(),
        reason_code: format!("mcp.check.{runtime_state}"),
        config_digest: "sha256:fixture".to_owned(),
        catalog_digest: String::new(),
        startup_policy: "on_demand".to_owned(),
        read_only: true,
        operator_attest_read_only: false,
        read_only_source: "none".to_owned(),
        credential_refs: Vec::new(),
        trust_state: "trusted".to_owned(),
        allowed_tool_name_prefixes: Vec::new(),
        allowed_resource_uri_prefixes: Vec::new(),
        latest_check: Some(McpServerCheckEvidenceSnapshot {
            evidence_id: format!("evidence-{server_id}"),
            workspace_id: "default".to_owned(),
            server_id: server_id.to_owned(),
            config_digest: "sha256:fixture".to_owned(),
            runtime_state: runtime_state.to_owned(),
            reason_code: format!("mcp.check.{runtime_state}"),
            message: format!("MCP server is {runtime_state}"),
            credential_refs: Vec::new(),
            trust_state: "trusted".to_owned(),
            startup_result: if runtime_state == "ready" {
                "initialized"
            } else {
                "failed"
            }
            .to_owned(),
            timeout_ms: 5_000,
            tool_count: 0,
            resource_count: 0,
            degraded_resource_count: 0,
            degraded_tool_count: 0,
            transport: "stdio".to_owned(),
            endpoint_summary: "local stdio".to_owned(),
            network_egress_posture: "none".to_owned(),
            tls_policy: "not_applicable".to_owned(),
            response_byte_bound: 0,
            transport_error_category: String::new(),
            redaction_marker: "redacted".to_owned(),
            checked_at: "2026-07-13T00:00:00Z".to_owned(),
            runtime_kind: "system".to_owned(),
            runtime_source: "path".to_owned(),
            runtime_resolution_state: runtime_state.to_owned(),
            runtime_version: String::new(),
            runtime_path_label: "system-path".to_owned(),
            runtime_reason_code: format!("runtime.{runtime_state}"),
            grant_status: None,
            active_mutation_grant_count: 0,
            mutation_scope: None,
            descriptor_hint_conflicts: Vec::new(),
        }),
        next_action: String::new(),
        runtime_kind: "system".to_owned(),
        runtime_source: "path".to_owned(),
        runtime_resolution_state: runtime_state.to_owned(),
        runtime_version: String::new(),
        runtime_path_label: "system-path".to_owned(),
        runtime_reason_code: format!("runtime.{runtime_state}"),
        authorization_state: None,
        authorization_reason_code: None,
        authorization_expiry: None,
        authorization_redaction_marker: None,
        grant_status: None,
        active_mutation_grant_count: 0,
        mutation_scope: None,
        descriptor_hint_conflicts: Vec::new(),
        mutation_risk_class: None,
        network_scope: None,
    }
}

fn provider_status() -> ProviderStatusSnapshot {
    ProviderStatusSnapshot {
        provider: "stub".to_owned(),
        api_format: "stub".to_owned(),
        configured_tool_name_policy: "auto".to_owned(),
        effective_tool_name_policy: "passthrough".to_owned(),
        provider_family: "stub".to_owned(),
        api_version: None,
        active_model: "stub-model".to_owned(),
        base_url: None,
        api_key_env: None,
        timeout_secs: 30,
        streaming: true,
        tool_calls: true,
        max_context_units: None,
        unsupported_feature_reason: None,
        streaming_state: "supported".to_owned(),
        streaming_unsupported_reason: None,
        tool_calls_state: "supported".to_owned(),
        tool_calls_unsupported_reason: None,
        runtime_implementation: "stub".to_owned(),
        active_route_summary: "stub/stub-model".to_owned(),
        fallback_routes: Vec::new(),
        streaming_mode: "complete".to_owned(),
        catalog_validation_state: "not_enforced".to_owned(),
        rollback_hint: String::new(),
        latest_provider_check_status: String::new(),
        latest_provider_check_reason: String::new(),
        latest_provider_fallback_summary: "none".to_owned(),
        latest_provider_error_category: String::new(),
        latest_provider_error_message: String::new(),
    }
}

fn scripted_backend(
    probe: Result<(), ClientError>,
    readiness: ReadinessSnapshot,
    mcp: Vec<McpServerOperatorSnapshot>,
) -> ScriptedDoctorBackend {
    ScriptedDoctorBackend {
        probe,
        readiness: Ok(readiness),
        mcp: Ok(mcp),
        knowledge: Ok(KnowledgeListSnapshot {
            backends: Vec::new(),
            sources: Vec::new(),
            invalid_sources: Vec::new(),
            validation_errors: Vec::new(),
        }),
        provider: Ok(provider_status()),
        calls: Arc::new(Mutex::new(Vec::new())),
    }
}

fn knowledge_backend(
    state: Option<&str>,
    required: bool,
    prompt_retrieval: &str,
) -> KnowledgeBackendSnapshot {
    KnowledgeBackendSnapshot {
        backend_id: "docs".to_owned(),
        display_name: "Docs".to_owned(),
        adapter_kind: "filesystem".to_owned(),
        enabled: true,
        required,
        prompt_retrieval: prompt_retrieval.to_owned(),
        source_scope: "workspace".to_owned(),
        location_label: "authorized-root".to_owned(),
        allow_network: false,
        allow_local_process: false,
        capabilities: KnowledgeCapabilitiesSnapshot {
            keyword: true,
            vector: false,
            hybrid: false,
            metadata_filter: false,
            fetch: true,
            freshness: true,
            citations: true,
            max_query_bytes: 4_096,
            max_top_k: 8,
            max_result_count: 8,
            max_result_bytes: 65_536,
        },
        source: None,
        latest_check: state.map(|state| KnowledgeCheckSnapshot {
            backend_id: "docs".to_owned(),
            state: state.to_owned(),
            reason_code: format!("knowledge.backend.{state}"),
            inspected_count: 1,
            readable_count: usize::from(state == "ready") as u32,
            failure_count: usize::from(state != "ready") as u32,
            latency_bucket: "under_10_ms".to_owned(),
            checked_at: "2026-07-28T00:00:00Z".to_owned(),
        }),
    }
}

fn knowledge_list(
    backends: Vec<KnowledgeBackendSnapshot>,
    validation_errors: Vec<KnowledgeValidationSnapshot>,
) -> KnowledgeListSnapshot {
    KnowledgeListSnapshot {
        backends,
        sources: Vec::new(),
        invalid_sources: Vec::new(),
        validation_errors,
    }
}

async fn run_scripted(
    profile_dir: std::path::PathBuf,
    continue_on_failure: bool,
    backend: &ScriptedDoctorBackend,
) -> zen_agent_cli::doctor::DoctorReport {
    zen_agent_cli::doctor::run_doctor_with_backend(
        DoctorOptions {
            endpoint: Some("http://127.0.0.1:50051".to_owned()),
            profile_dir: Some(profile_dir),
            continue_on_failure,
        },
        backend,
    )
    .await
}

#[tokio::test]
async fn doctor_passes_when_service_healthy() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let profile = temp.path().join("profile");
    std::fs::create_dir_all(&profile)?;
    let backend = scripted_backend(Ok(()), ready_snapshot(), Vec::new());
    let report = zen_agent_cli::doctor::run_doctor_with_backend(
        DoctorOptions {
            endpoint: Some("http://127.0.0.1:50051".to_owned()),
            profile_dir: Some(profile),
            continue_on_failure: false,
        },
        &backend,
    )
    .await;
    assert!(report.ok);
    assert_eq!(report.exit_code, 0);
    assert_eq!(
        *backend.calls.lock().unwrap(),
        ["probe", "readiness", "knowledge", "mcp", "provider"]
    );
    Ok(())
}

#[tokio::test]
async fn doctor_fails_with_actionable_message_when_unreachable() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let profile = temp.path().join("profile");
    std::fs::create_dir_all(&profile)?;
    for error in [
        ClientError::Unreachable {
            endpoint: "http://127.0.0.1:1".to_owned(),
        },
        ClientError::Timeout {
            endpoint: "http://127.0.0.1:1".to_owned(),
        },
    ] {
        let backend = scripted_backend(Err(error), ready_snapshot(), Vec::new());
        let report = run_scripted(profile.clone(), false, &backend).await;
        assert_eq!(report.exit_code, 2);
        assert_eq!(*backend.calls.lock().unwrap(), ["probe"]);
        assert_eq!(report.checks[1].status, DoctorCheckStatus::Skipped);
        assert_eq!(report.checks[2].status, DoctorCheckStatus::Skipped);
        assert_eq!(report.checks[4].status, DoctorCheckStatus::Pass);
        assert!(report.checks[0].remediation.is_some());
    }
    Ok(())
}

#[tokio::test]
async fn readiness_failure_stops_mcp_unless_continue_is_set() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let profile = temp.path().join("profile");
    std::fs::create_dir_all(&profile)?;
    let stopped = scripted_backend(Ok(()), blocked_snapshot(), Vec::new());
    let stopped_report = run_scripted(profile.clone(), false, &stopped).await;
    assert_eq!(stopped_report.exit_code, 1);
    assert_eq!(*stopped.calls.lock().unwrap(), ["probe", "readiness"]);
    let continued = scripted_backend(Ok(()), blocked_snapshot(), Vec::new());
    let _ = run_scripted(profile, true, &continued).await;
    assert_eq!(
        *continued.calls.lock().unwrap(),
        ["probe", "readiness", "knowledge", "mcp", "provider"]
    );
    Ok(())
}

#[tokio::test]
async fn mcp_partial_failure_warns_and_all_failure_fails() -> anyhow::Result<()> {
    let partial = zen_agent_cli::doctor::classify_mcp_servers_for_test(vec![
        mcp_server("one", "ready"),
        mcp_server("two", "blocked"),
    ]);
    let all = zen_agent_cli::doctor::classify_mcp_servers_for_test(vec![
        mcp_server("one", "blocked"),
        mcp_server("two", "blocked"),
    ]);
    assert_eq!(partial.status, DoctorCheckStatus::Warn);
    assert_eq!(all.status, DoctorCheckStatus::Fail);
    assert_eq!(
        zen_agent_cli::doctor::classify_mcp_servers_for_test(Vec::new()).status,
        DoctorCheckStatus::Pass,
    );
    Ok(())
}

#[test]
fn doctor_classifies_passive_knowledge_state_without_active_checks() {
    use zen_agent_cli::doctor::classify_knowledge_backends_for_test;

    assert_eq!(
        classify_knowledge_backends_for_test(knowledge_list(Vec::new(), Vec::new())).status,
        DoctorCheckStatus::Pass
    );
    assert_eq!(
        classify_knowledge_backends_for_test(knowledge_list(
            vec![knowledge_backend(Some("ready"), false, "automatic")],
            Vec::new()
        ))
        .status,
        DoctorCheckStatus::Pass
    );
    assert_eq!(
        classify_knowledge_backends_for_test(knowledge_list(
            vec![knowledge_backend(Some("degraded"), false, "automatic")],
            Vec::new()
        ))
        .status,
        DoctorCheckStatus::Warn
    );
    assert_eq!(
        classify_knowledge_backends_for_test(knowledge_list(
            vec![knowledge_backend(Some("blocked"), true, "automatic")],
            Vec::new()
        ))
        .status,
        DoctorCheckStatus::Fail
    );
    assert_eq!(
        classify_knowledge_backends_for_test(knowledge_list(
            vec![knowledge_backend(Some("ready"), true, "automatic")],
            vec![KnowledgeValidationSnapshot {
                backend_id: Some("docs".to_owned()),
                reason_code: "knowledge.config.invalid".to_owned(),
                message: "invalid".to_owned(),
            }]
        ))
        .status,
        DoctorCheckStatus::Fail
    );
}
fn run_zen(args: &[&str]) -> std::process::Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_zen"))
        .args(args)
        .env_remove("ZEN_AGENT_ENDPOINT")
        .output()
        .expect("run zen")
}

#[test]
fn doctor_binary_returns_stable_unreachable_exit() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let profile = temp.path().join("profile");
    std::fs::create_dir_all(&profile)?;
    let output = run_zen(&[
        "--endpoint",
        "http://127.0.0.1:1",
        "--profile-dir",
        profile.to_str().unwrap(),
        "ops",
        "doctor",
        "--json",
    ]);
    assert_eq!(output.status.code(), Some(4));
    assert!(output.stderr.is_empty());
    let value: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(value["schema_version"], 1);
    assert_eq!(value["ok"], false);
    assert_eq!(value["error"]["category"], "service_unreachable");
    assert_eq!(value["error"]["code"], "UNREACHABLE");
    Ok(())
}

#[test]
fn doctor_binary_reports_invalid_config_instead_of_aborting_early() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = LocalProfileLayout::from_profile_dir(temp.path().join("profile"));
    std::fs::create_dir_all(&layout.profile_dir)?;
    std::fs::write(&layout.client_config_path, "{not json")?;
    let output = run_zen(&[
        "--profile-dir",
        layout.profile_dir.to_str().unwrap(),
        "ops",
        "doctor",
        "--json",
    ]);
    assert_eq!(output.status.code(), Some(3));
    let value: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(value["schema_version"], 1);
    assert_eq!(value["ok"], false);
    assert_eq!(value["error"]["category"], "config");
    assert_eq!(value["error"]["code"], "DOCTOR_CHECK_FAILED");
    let message = value["error"]["message"]
        .as_str()
        .expect("doctor failure message is a string");
    assert!(
        message.contains("client_config"),
        "doctor failure must name the failing check, got: {message}"
    );
    let checks = value["error"]["details"]["checks"]
        .as_array()
        .expect("doctor failure must carry structured checks");
    assert!(
        checks
            .iter()
            .any(|check| check["name"] == "client_config" && check["status"] == "fail"),
        "structured checks must contain the failing client_config check, got: {checks:?}"
    );
    Ok(())
}
#[tokio::test]
async fn doctor_binary_passes_with_embedded_service() -> anyhow::Result<()> {
    let (endpoint, shutdown_tx, server_task) = support::spawn_test_server().await?;
    let temp = tempfile::tempdir()?;
    let profile = temp.path().join("profile");
    std::fs::create_dir_all(&profile)?;
    let profile_for_command = profile.clone();
    let endpoint_for_command = endpoint.clone();
    let output = tokio::task::spawn_blocking(move || {
        std::process::Command::new(env!("CARGO_BIN_EXE_zen"))
            .arg("--endpoint")
            .arg(endpoint_for_command)
            .arg("--profile-dir")
            .arg(profile_for_command)
            .arg("ops")
            .arg("doctor")
            .arg("--json")
            .output()
            .expect("run healthy zen doctor")
    })
    .await?;
    assert_eq!(output.status.code(), Some(0));
    assert!(output.stderr.is_empty());
    let value: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(value["ok"], true);
    assert_eq!(value["data"]["checks"].as_array().map(Vec::len), Some(7));
    assert!(value["data"]["checks"]
        .as_array()
        .unwrap()
        .iter()
        .any(|check| check["name"] == "knowledge_aggregate" && check["status"] == "pass"));
    support::shutdown_test_server(shutdown_tx, server_task).await?;
    Ok(())
}
#[test]
fn doctor_output_redacts_secret_bearing_messages() {
    let report = DoctorReport::from_checks(
        vec![DoctorCheckResult::fail(
            "service_probe",
            "Bearer SECRET_TOKEN tenant_access_token=TENANT_SECRET app_secret=APP_SECRET",
            "Check service configuration.",
        )],
        false,
    );
    for rendered in [
        render_doctor_human(&report),
        render_doctor_json(&report).unwrap(),
    ] {
        assert!(!rendered.contains("SECRET_TOKEN"));
        assert!(!rendered.contains("TENANT_SECRET"));
        assert!(!rendered.contains("APP_SECRET"));
        assert!(rendered.contains("[REDACTED]"));
    }
}

#[test]
fn doctor_production_source_is_read_only() {
    let source = include_str!("../src/doctor.rs");
    for forbidden in [
        "check_mcp_server(",
        "check_provider_profile(",
        "set_",
        "upsert_",
        "create_",
        "delete_",
        "std::process::Command",
        "fs::write",
        "create_dir_all",
        "initialize_workspace_local_profile",
    ] {
        assert!(
            !source.contains(forbidden),
            "doctor contains forbidden capability: {forbidden}"
        );
    }
    for required in [
        "probe_service",
        "get_readiness",
        "get_provider_status",
        "list_mcp_servers",
    ] {
        assert!(source.contains(required), "doctor must reuse {required}");
    }
}

#[tokio::test]
async fn doctor_projects_session_skill_readiness_without_storage_details() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let profile = temp.path().join("profile");
    std::fs::create_dir_all(&profile)?;
    let action = "Check session skill storage health and retry readiness.";
    let snapshot = ReadinessSnapshot {
        checks: vec![ReadinessCheckSnapshot {
            check_id: "session_skills".to_owned(),
            category: "diagnostics".to_owned(),
            state: "blocked".to_owned(),
            reason_code: "skill.readiness.store_unavailable".to_owned(),
            message: "session skill persistence could not be inspected".to_owned(),
            evidence_json: r#"{"internal":"SqliteRuntimeStateStore","raw":"secret"}"#.to_owned(),
            next_action: Some(action.to_owned()),
        }],
        overall_state: "blocked".to_owned(),
        summary: ReadinessSummarySnapshot {
            ready_count: 0,
            warning_count: 0,
            blocked_count: 1,
        },
        next_actions: vec![action.to_owned()],
        ..ready_snapshot()
    };
    let backend = scripted_backend(Ok(()), snapshot, Vec::new());
    let report = run_scripted(profile, false, &backend).await;

    for rendered in [render_doctor_human(&report), render_doctor_json(&report)?] {
        assert!(rendered.contains(action));
        assert!(!rendered.contains("SqliteRuntimeStateStore"));
        assert!(!rendered.contains("secret"));
        assert!(!rendered.contains("evidence_json"));
    }
    Ok(())
}
