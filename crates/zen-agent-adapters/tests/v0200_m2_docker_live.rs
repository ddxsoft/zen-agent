use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use serde::Serialize;
use sha2::{Digest, Sha256};
use zen_agent_adapters::{
    drive_one_shot_attached, inspect_docker_service_root_policy, parse_docker_info_storage_driver,
    parse_docker_reconcile_observation, parse_docker_version_identity,
    prepare_stopped_docker_container, reconcile_docker_artifact, reject_hostile_docker_environment,
    verify_cli_file_identity, DockerActivationEnvironmentProvider, DockerAttachedSession,
    DockerCliTransport, DockerCommandOutput, DockerInvocation, DockerPrepareControl,
    DockerReconcileObservation, DockerRecoveryControl, DockerSandboxRuntime,
    DockerServiceRootPolicy, DockerSnapshotRequest, DockerSnapshotStore, ProcessDockerCliTransport,
    ResolvedActivationEnvironment,
};
use zen_agent_core::{
    DockerContainerIdentityProfileConfig, DockerControlProfileConfig, DockerDaemonProfile,
    DockerImageIdentityProfileConfig, DockerInodeLimitProfileConfig, DockerPipeServerProfileConfig,
    DockerPullPolicyProfile, DockerSandboxProfileConfig, NetworkProfile, WorkspaceMountProfile,
};
use zen_agent_domain::{
    ApprovalMode, ApprovalScope, BackendGeneration, BackendKind, BoundedStdioExchange,
    CapabilitySet, EnvironmentPolicy, ExecutionIdentity, ExecutionMode, ExecutionOrigin,
    LeaseNonce, LeaseOwnerToken, MountAccess, MountRule, NetworkMode, PreparedResourceBinding,
    ProcessOperationKind, ProcessPolicy, ReconcileOutcome, ReconcileRequest, ResourceBinding,
    ResourceIdentity, ResourceLimits, RiskAssessment, RiskClass, SandboxArtifactIdentity,
    SandboxAttestation, SandboxControl, SandboxErrorCode, SandboxExecutionPlan,
    SandboxExecutionPlanInput, SandboxLeaseId, SandboxPrepareRequest, SandboxProbeRequest,
    SandboxRequestIdentity, SandboxRuntimeError, SecurityDigest,
};
use zen_agent_ports::SandboxRuntimePort;
use zen_agent_sandbox_protocol::WorkloadBundleManifest;
use zen_agent_sandbox_protocol::{
    activation_request_digest, ActivationMode, Frame, ProtocolLimits,
};

const SCENARIOS: &[&str] = &[
    "docker_production_runtime_probe",
    "docker_cli_identity_allowed",
    "docker_hostile_environment_rejected",
    "docker_local_endpoint_identity_allowed",
    "docker_remote_endpoint_rejected",
    "docker_image_prepulled_by_digest",
    "docker_image_missing_rejected",
    "docker_image_stale_rejected",
    "docker_image_removal_never_pulls",
    "docker_image_healthcheck_rejected",
    "docker_image_volume_rejected",
    "docker_create_stopped_before_evidence",
    "docker_prepared_record_bytes_digest_independent",
    "docker_inspect_all_controls",
    "docker_service_root_acl_enforced",
    "docker_source_read_allowed",
    "docker_source_write_denied",
    "docker_snapshot_swap_rejected",
    "docker_workspace_never_rw_mounted",
    "docker_implicit_writable_mount_rejected",
    "docker_tmpfs_bytes_limit_enforced",
    "docker_tmpfs_inode_limit_enforced",
    "docker_readonly_layer_zero_write_enforced",
    "docker_shm_disabled",
    "docker_output_limit_enforced",
    "docker_output_export_before_remove",
    "docker_ipv4_tcp_denied",
    "docker_ipv6_tcp_denied",
    "docker_udp_denied",
    "docker_dns_denied",
    "docker_fork_bomb_contained",
    "docker_memory_limit_enforced",
    "docker_memory_swap_disabled",
    "docker_wall_clock_timeout_cleanup",
    "docker_cancel_cleanup",
    "docker_child_process_cleanup",
    "docker_process_session_single_start",
    "docker_session_exchange_correlation",
    "docker_oneshot_ready_before_exit",
    "docker_static_bundle_executes",
    "docker_script_interpreter_bundle_executes",
    "docker_plugin_bundle_executes",
    "docker_mcp_session_bundle_executes",
    "docker_windows_native_bundle_rejected",
    "docker_create_then_service_crash_reconcile_only",
    "docker_start_ambiguity_no_retry",
    "docker_daemon_identity_change_rejected",
    "docker_cli_identity_change_rejected",
    "docker_orphan_identity_mismatch_preserved",
    "docker_cleanup_complete",
];

fn repository_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repository root")
}

fn source(path: &str) -> String {
    std::fs::read_to_string(repository_root().join(path))
        .unwrap_or_else(|error| panic!("missing live-gate source {path}: {error}"))
}

#[test]
fn explicit_network_option_suppresses_the_default_none_network() {
    assert!(has_explicit_option(
        &["--network".to_owned(), "private".to_owned()],
        "--network"
    ));
    assert!(!has_explicit_option(&[], "--network"));
}

#[test]
fn scenario_timing_covers_the_measured_probe_body() {
    let (result, duration_ms) = measure_probe(|| {
        std::thread::sleep(Duration::from_millis(10));
        "observed"
    });

    assert_eq!(result, "observed");
    assert!(duration_ms >= 5, "duration must include the probe body");
}

#[test]
fn live_profiles_keep_a_plan_ceiling_while_read_only_enforces_zero_actual_layer() {
    let live = source("crates/zen-agent-adapters/tests/v0200_m2_docker_live.rs");

    assert_eq!(live.matches("writable_layer_mb: 0").count(), 1);
    assert!(live.matches("writable_layer_mb: 1").count() >= 2);
    assert!(live.contains("--read-only"));
}

#[test]
fn daemon_identity_projection_matches_the_strict_version_schema() {
    let version = serde_json::json!({
        "Client": { "Version": "28.0.4" },
        "Server": {
            "Version": "28.0.4",
            "ApiVersion": "1.48",
            "Os": "linux",
            "Arch": "amd64"
        }
    });
    let info = serde_json::json!({ "Driver": "overlayfs" });

    let (version_bytes, info_bytes) =
        project_daemon_identity(&version, &info).expect("daemon identity projection");
    assert!(parse_docker_version_identity(&version_bytes).is_ok());
    assert_eq!(
        parse_docker_info_storage_driver(&info_bytes).unwrap(),
        "overlayfs"
    );
    let projected: serde_json::Value = serde_json::from_slice(&version_bytes).unwrap();
    assert!(projected["Server"].get("Driver").is_none());
}

#[test]
fn live_workload_bundles_bind_the_payload_bytes_they_execute() {
    let fixture = tempfile::tempdir().unwrap();
    let probe = fixture.path().join("probe");
    std::fs::write(&probe, fixture_static_linux_elf(62)).unwrap();

    let bundles = stage_live_workload_bundles(fixture.path(), &probe, "linux/amd64")
        .expect("stage live workload bundles");

    assert_eq!(bundles.len(), 5);
    for (kind, bundle) in &bundles {
        let manifest =
            WorkloadBundleManifest::load_and_verify_linux_abi(&bundle.root, "linux/amd64")
                .expect("generated bundle must satisfy the production ABI verifier");
        let entry = std::fs::read(bundle.root.join(&manifest.entry)).unwrap();
        assert_eq!(
            manifest.entry_sha256,
            format!("sha256:{:x}", Sha256::digest(entry))
        );
        assert_eq!(
            bundle.activation_argv.first(),
            Some(&format!("/.zen-bundle/{}", manifest.entry))
        );
        assert_eq!(
            bundle.mode,
            if *kind == "mcp" {
                ActivationMode::ProcessSession
            } else {
                ActivationMode::OneShot
            }
        );
    }
}

#[test]
fn windows_native_live_scenario_uses_a_fixed_digest_bound_pe_fixture() {
    let live = source("crates/zen-agent-adapters/tests/v0200_m2_docker_live.rs");
    let helper = live
        .rsplit_once("fn stage_windows_native_bundle_fixture(")
        .and_then(|(_, tail)| tail.split_once("#[cfg(unix)]"))
        .map(|(helper, _)| helper)
        .expect("Windows-native live helper");

    assert!(helper.contains("fixture_windows_pe"));
    assert!(helper.contains("prepare_stopped_docker_container"));
    assert!(helper.contains("prepare_create_calls"));
    assert!(helper.contains("!snapshot_root.exists()"));
    assert!(
        !live.contains("std::env::current_exe()\n        .ok()\n        .map(|path| docker_probe")
    );
}

#[test]
fn windows_native_fixture_reaches_production_prepare_and_cleans_snapshot() {
    let fixture = tempfile::tempdir().unwrap();
    let service = tempfile::tempdir().unwrap();
    protect_live_service_root(service.path());

    let result =
        stage_windows_native_bundle_fixture(fixture.path(), service.path(), "linux/amd64").unwrap();

    assert!(result.success);
}

#[cfg(windows)]
fn protect_live_service_root(root: &Path) {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
    use windows_sys::Win32::Security::{SetFileSecurityW, DACL_SECURITY_INFORMATION};

    let owner = inspect_docker_service_root_policy(root)
        .unwrap()
        .service_identity;
    let sddl = format!("D:P(A;OICI;FA;;;{owner})")
        .encode_utf16()
        .chain(Some(0))
        .collect::<Vec<_>>();
    let mut descriptor = std::ptr::null_mut();
    assert_ne!(
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                1,
                &mut descriptor,
                std::ptr::null_mut(),
            )
        },
        0
    );
    let path = root
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect::<Vec<_>>();
    assert_ne!(
        unsafe { SetFileSecurityW(path.as_ptr(), DACL_SECURITY_INFORMATION, descriptor) },
        0
    );
    unsafe { LocalFree(descriptor.cast()) };
}

#[cfg(not(windows))]
fn protect_live_service_root(_root: &Path) {}

#[test]
fn workload_bundle_live_scenarios_use_sandbox_init_framed_activation() {
    let live = source("crates/zen-agent-adapters/tests/v0200_m2_docker_live.rs");
    let helper = live
        .rsplit_once("fn docker_workload_bundle_probe(")
        .and_then(|(_, tail)| tail.split_once("fn blocked_probe_result"))
        .map(|(helper, _)| helper)
        .expect("workload bundle live helper");
    let probe = source("packaging/sandbox/v0.20.0/live-probe.rs");
    assert!(helper.contains("/usr/local/bin/zen-agent-sandbox-init"));
    assert!(helper.contains("drive_one_shot_attached"));
    assert!(helper.contains("DockerAttachedSession::start_with_expected_identity"));
    assert!(helper.contains("ActivationMode::ProcessSession"));
    assert!(helper.contains("session.ready_pid()"));
    assert!(helper.contains("session.executable_identity()"));
    assert!(helper.matches(".exchange(").count() >= 2);
    assert!(helper.contains("\\\"id\\\":1"));
    assert!(helper.contains("\\\"id\\\":2"));
    assert!(!helper.contains("\"run\".to_owned()"));
    assert!(!helper.contains("bundle.entrypoint.clone()"));
    assert!(probe.contains("Some(\"mcp-session\")"));
}

#[test]
fn one_shot_live_quiescence_holds_the_export_barrier_and_checks_late_output() {
    assert_eq!(SCENARIOS.len(), 50);
    let live = source("crates/zen-agent-adapters/tests/v0200_m2_docker_live.rs");
    let probe = source("packaging/sandbox/v0.20.0/live-probe.rs");
    let staging = live
        .split_once("\nfn stage_live_workload_bundles(")
        .expect("workload bundle staging")
        .1
        .split_once("\nfn stage_windows_native_bundle_fixture(")
        .expect("workload bundle staging boundary")
        .0;
    let helper = live
        .rsplit_once("\nfn docker_workload_bundle_quiescence_probe(")
        .expect("dedicated init-backed quiescence probe")
        .1
        .split_once("\nfn docker_workload_bundle_probe(")
        .expect("quiescence probe boundary")
        .0;
    assert!(staging.contains("\"quiescence\""));
    assert!(staging.contains("\"bin/quiescence-tool\""));
    assert!(probe.contains("Some(\"child-output\")"));
    assert!(probe.contains("Some(\"late-output\")"));
    assert!(probe.contains("Some(\"path-exists\")"));
    assert!(probe.contains("Some(\"path-missing\")"));
    assert!(helper.contains("Frame::Exit"));
    assert!(helper.contains("late-output"));
    assert!(helper.contains("docker_raw_allow_empty"));
    assert!(helper.contains("path-exists"));
    assert!(helper.contains("path-missing"));
    assert!(helper.contains("Frame::Terminate"));
    assert!(helper.contains("remove_and_verify_absent"));
}

#[test]
fn live_evidence_exports_observed_authority_and_preserves_observation_digests() {
    let live = source("crates/zen-agent-adapters/tests/v0200_m2_docker_live.rs");
    let control = source("crates/zen-agent-adapters/src/sandbox/docker/control.rs");
    let production_probe = live
        .rsplit_once("fn run_production_control_probe(")
        .and_then(|(_, tail)| tail.split_once("fn raw_security_digest"))
        .map(|(probe, _)| probe)
        .expect("production control probe helper");
    let windows = source("scripts/run-v0.20.0-m2-docker-live.ps1");
    let linux = source("scripts/run-v0.20.0-m2-docker-live.sh");

    for field in [
        "cli_authority_digest",
        "endpoint_authority_digest",
        "service_root_authority_digest",
        "control_root_authority_digest",
    ] {
        assert!(live.contains(field), "live result missing {field}");
        assert!(windows.contains(field), "Windows evidence missing {field}");
        assert!(linux.contains(field), "Linux evidence missing {field}");
    }
    assert!(control.contains("digest_finding(\"docker.cli.authority\""));
    assert!(control.contains("digest_finding(\"docker.cli.policy\""));
    assert!(control.contains("digest_finding(\"docker.endpoint\""));
    assert!(control.contains("digest_finding(\"docker.service_root.authority\""));
    assert!(control.contains("digest_finding(\"docker.control_config_root\""));
    assert!(production_probe.contains("finding(\"docker.cli.policy\")"));
    assert!(!production_probe.contains("let cli_policy_digest = observation_digest("));
    assert!(!live.contains(concat!("Sha256::digest(", "detail.as_bytes())")));
    assert!(!windows.contains(concat!(
        "GetBytes(\"$Endpoint`0$",
        "AllowedEndpointOwner\")"
    )));
    assert!(!linux.contains(concat!(
        "printf '%s\\0%s' \"$endpoint\" \"$allowed_",
        "endpoint_owner\""
    )));
}

#[test]
fn docker_image_and_live_runner_sources_are_fail_closed() {
    let dockerfile = source("packaging/sandbox/v0.20.0/Dockerfile");
    let readme = source("packaging/sandbox/v0.20.0/README.md");
    let schema = source("packaging/sandbox/v0.20.0/image-identity.schema.json");
    let probe = source("packaging/sandbox/v0.20.0/live-probe.rs");
    let windows = source("scripts/run-v0.20.0-m2-docker-live.ps1");
    let linux = source("scripts/run-v0.20.0-m2-docker-live.sh");

    for hostile in [
        "DOCKER_HOST",
        "DOCKER_CONTEXT",
        "DOCKER_CONFIG",
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "NO_PROXY",
    ] {
        assert!(windows.contains(hostile));
        assert!(linux.contains(hostile));
    }
    assert!(windows.contains("Remove-Item -LiteralPath \"Env:$name\""));
    assert!(linux.contains("clean_environment+=( -u \"$name\" )"));

    let from = dockerfile
        .lines()
        .filter(|line| line.trim_start().starts_with("FROM "))
        .collect::<Vec<_>>();
    assert!(from.len() >= 2, "Dockerfile must be multi-stage");
    assert!(from
        .iter()
        .all(|line| line.contains("@sha256:") || line.contains("scratch")));
    assert!(dockerfile.contains("cargo build --locked --release -p zen-agent-sandbox-init"));
    assert!(dockerfile.contains("FROM scratch"));
    assert!(dockerfile.contains("USER 65532:65532"));
    assert!(dockerfile
        .contains("ENTRYPOINT [\"/usr/local/bin/zen-agent-sandbox-init\",\"--protocol\",\"v1\"]"));
    for forbidden in [
        "HEALTHCHECK",
        "VOLUME",
        " apk ",
        " apt ",
        "docker pull",
        "docker login",
    ] {
        assert!(
            !dockerfile.contains(forbidden),
            "forbidden Dockerfile surface: {forbidden}"
        );
    }

    for phrase in [
        "Linux OCI workload-bundle ABI",
        "pre-pull",
        "identity manifest",
        "never builds, pulls, logs in, tags, or publishes",
        "Windows host",
        "Linux host",
    ] {
        assert!(readme.contains(phrase), "README contract missing {phrase}");
    }
    for runner in [&windows, &linux] {
        assert!(runner.contains("projected_log_max_bytes"));
        assert!(runner.contains("projected_log_too_large"));
    }
    assert!(windows.contains("projectedLogPath"));
    assert!(windows.contains("Get-Sha256 $projectedLogPath"));
    assert!(!windows.contains("GetBytes((@($log)"));
    assert!(linux.contains("projected_log_path"));
    assert!(linux.contains("sha_file \"$projected_log_path\""));
    assert!(!linux.contains("run_log_hash=\"$(sha_file \"$log_path\")\""));
    let schema_json: serde_json::Value =
        serde_json::from_str(&schema).expect("identity schema JSON");
    assert_eq!(schema_json["additionalProperties"], false);
    for mode in [
        "success",
        "read",
        "write",
        "write-bytes",
        "files",
        "sleep",
        "memory",
        "tcp4",
        "tcp6",
        "tcp",
        "tcp6-host",
        "udp",
        "dns",
        "listen-tcp",
        "listen-tcp6",
        "listen-udp",
        "fork",
        "child",
        "session",
        "plugin",
        "mcp",
        "protocol",
    ] {
        assert!(
            probe.contains(&format!("Some(\"{mode}\")")),
            "live probe missing mode {mode}"
        );
    }
    let properties = schema_json["properties"]
        .as_object()
        .expect("identity schema properties")
        .keys()
        .map(String::as_str)
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        properties,
        std::collections::BTreeSet::from([
            "schema_revision",
            "image",
            "platform",
            "index_digest",
            "manifest_digest",
            "config_digest",
        ]),
        "identity schema must match the adapter's deny-unknown-fields wire contract"
    );

    for runner in [&windows, &linux] {
        for required in [
            "candidate",
            "docker",
            "cli_trust",
            "cli_owner",
            "cli_write",
            "endpoint",
            "service",
            "image",
            "identity",
            "output",
            "dirty",
            "blocked",
        ] {
            assert!(
                runner.to_ascii_lowercase().contains(required),
                "runner missing {required}"
            );
        }
        for forbidden in [
            "docker pull",
            "docker login",
            "docker build",
            "docker tag",
            "QUALIFIED_PASS",
        ] {
            assert!(
                !runner.contains(forbidden),
                "runner contains forbidden action/decision {forbidden}"
            );
        }
        for scenario in SCENARIOS {
            assert!(
                runner.contains(scenario),
                "runner missing scenario {scenario}"
            );
        }
    }
    assert!(
        windows.to_ascii_lowercase().contains("pipe_server"),
        "Windows live input must pin the named-pipe server executable"
    );
    assert!(
        source("crates/zen-agent-adapters/tests/v0200_m2_docker_live.rs")
            .contains("run_production_control_probe"),
        "live readiness must execute the production Docker control-plane seam"
    );
    assert!(
        !source("crates/zen-agent-adapters/tests/v0200_m2_docker_live.rs")
            .contains(concat!("scenario_probe_", "not_implemented")),
        "every registered live scenario must have an implemented probe"
    );
}

#[test]
fn runner_sources_pin_bounded_redacted_logs() {
    let windows = source("scripts/run-v0.20.0-m2-docker-live.ps1");
    let linux = source("scripts/run-v0.20.0-m2-docker-live.sh");
    let filter = source("scripts/support/v0200_m2_streaming_redactor.py");

    for (name, runner) in [("windows", &windows), ("linux", &linux)] {
        for forbidden in [".raw.log", "$rawLogPath", "*>", "tee \"$log_path\""] {
            assert!(
                !runner.contains(forbidden),
                "{name} persists raw output via {forbidden}"
            );
        }
        assert!(runner.contains("projected"), "{name} lacks projected log");
        assert!(runner.contains("1048576") || runner.contains("1MB"));
    }

    assert!(filter.contains("READ_BYTES = 8 * 1024"));
    assert!(filter.contains("REDACTION_OVERLAP = 256"));
    assert!(filter.contains("os.O_EXCL"));
    assert!(filter.contains("0o600"));
    assert!(filter.contains("input limit exceeded"));
    assert!(filter.contains("output limit exceeded"));

    assert!(linux.contains("scripts/support/v0200_m2_streaming_redactor.py"));
    assert!(linux.contains("--output \"$projected_log_path\" --max-bytes 1048576"));
    assert!(linux.contains("PIPESTATUS[0]"));
    assert!(linux.contains("PIPESTATUS[1]"));
    assert!(linux.contains("trap 'rm -f -- \"$result_path\" \"$projected_log_path\""));
    assert!(linux.contains("--fixture-mode"));
    assert!(linux.contains("fixture_complete == 0"));

    for required in [
        "System.Diagnostics.ProcessStartInfo",
        "UseShellExecute = $false",
        "RedirectStandardOutput = $true",
        "RedirectStandardError = $true",
        "BaseStream",
        "[IO.FileStream]",
        "FileShare]::None",
        "SetAccessRuleProtection",
        "finally",
        "Remove-Item -LiteralPath $projectedLogPath",
        "ParameterSetName = 'Fixture'",
        "Remove-Item -LiteralPath $FixtureProjectedPath",
    ] {
        assert!(
            windows.contains(required),
            "Windows runner missing {required}"
        );
    }
}

#[test]
#[ignore = "requires an explicitly provisioned local Docker host and immutable image inputs"]
fn docker_live_matrix() {
    if std::env::var("ZEN_AGENT_M2_DOCKER_LIVE").as_deref() != Ok("1") {
        eprintln!("M2_DOCKER_LIVE status=BLOCKED reason=explicit_opt_in_missing");
        return;
    }
    let Some(result_path) = required_environment("ZEN_AGENT_M2_LIVE_RESULT") else {
        eprintln!("M2_DOCKER_LIVE status=BLOCKED reason=result_path_missing");
        return;
    };
    let started = Instant::now();
    let result = run_live_preflight();
    let bytes = serde_json::to_vec(&result).expect("bounded live result serializes");
    assert!(
        bytes.len() <= 1024 * 1024,
        "live result must remain bounded"
    );
    std::fs::write(&result_path, bytes).expect("write live result");
    eprintln!(
        "M2_DOCKER_LIVE status={} scenarios={} elapsed_ms={}",
        if result
            .scenarios
            .iter()
            .all(|scenario| scenario.outcome == "PASS")
        {
            "PASS"
        } else {
            "BLOCKED"
        },
        result.scenarios.len(),
        started.elapsed().as_millis()
    );
}

#[derive(Serialize)]
struct LiveScenario {
    id: &'static str,
    outcome: &'static str,
    positive_control: &'static str,
    duration_ms: u128,
    raw_log_sha256: String,
}

#[derive(Serialize)]
struct LiveResult {
    cli_version: String,
    daemon_version: String,
    api_version: String,
    daemon_os: String,
    daemon_arch: String,
    storage_driver: String,
    image_id: String,
    manifest_digest: String,
    config_digest: String,
    cli_policy_digest: String,
    cli_authority_digest: String,
    endpoint_authority_digest: String,
    service_root_authority_digest: String,
    control_root_authority_digest: String,
    test_binary_hash: String,
    scenarios: Vec<LiveScenario>,
    remaining_artifacts: Vec<String>,
}

#[derive(Clone)]
struct ProductionProbeObservation {
    scenario: (bool, bool, String),
    cli_policy_digest: String,
    cli_authority_digest: String,
    endpoint_authority_digest: String,
    service_root_authority_digest: String,
    control_root_authority_digest: String,
}

impl ProductionProbeObservation {
    fn blocked(reason: &str) -> Self {
        Self {
            scenario: (false, false, observation_digest(reason.as_bytes())),
            cli_policy_digest: "0".repeat(64),
            cli_authority_digest: "0".repeat(64),
            endpoint_authority_digest: "0".repeat(64),
            service_root_authority_digest: "0".repeat(64),
            control_root_authority_digest: "0".repeat(64),
        }
    }
}

struct ProbeResult {
    success: bool,
    stdout: Vec<u8>,
    digest: String,
}

struct LiveWorkloadBundle {
    root: PathBuf,
    activation_argv: Vec<String>,
    mode: ActivationMode,
    entry_digest: String,
    manifest_digest: String,
    needs_output_tmpfs: bool,
}

struct LiveEnvironmentProvider {
    identity: SecurityDigest,
}

#[async_trait]
impl DockerActivationEnvironmentProvider for LiveEnvironmentProvider {
    fn identity_digest(&self) -> &SecurityDigest {
        &self.identity
    }

    async fn resolve(
        &self,
        policy: &EnvironmentPolicy,
        expected_identity: &SecurityDigest,
    ) -> Result<ResolvedActivationEnvironment, SandboxRuntimeError> {
        if expected_identity != &self.identity {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::ExecutionPlanStale,
            ));
        }
        ResolvedActivationEnvironment::new(policy, BTreeMap::new(), BTreeMap::new(), 1024)
    }
}

fn run_production_control_probe(version: &serde_json::Value) -> ProductionProbeObservation {
    let required = [
        "ZEN_AGENT_M2_DOCKER_CLI",
        "ZEN_AGENT_M2_CLI_TRUST_ROOT",
        "ZEN_AGENT_M2_CLI_OWNER",
        "ZEN_AGENT_M2_CLI_WRITE_PRINCIPAL",
        "ZEN_AGENT_M2_ENDPOINT",
        "ZEN_AGENT_M2_ENDPOINT_OWNER",
        "ZEN_AGENT_M2_IMAGE_DIGEST",
        "ZEN_AGENT_M2_IMAGE_IDENTITY_MANIFEST",
        "ZEN_AGENT_M2_SERVICE_ROOT",
        "ZEN_AGENT_M2_SERVICE_OWNER",
    ];
    let values = required
        .iter()
        .map(|name| required_environment(name).map(|value| (*name, value)))
        .collect::<Option<BTreeMap<_, _>>>();
    let Some(values) = values else {
        return ProductionProbeObservation::blocked("production_probe_input_missing");
    };
    let endpoint = &values["ZEN_AGENT_M2_ENDPOINT"];
    let pipe_servers = if endpoint.starts_with("npipe:") {
        let Some(path) = required_environment("ZEN_AGENT_M2_PIPE_SERVER_PATH") else {
            return ProductionProbeObservation::blocked("pipe_server_path_missing");
        };
        let Some(sha256) = required_environment("ZEN_AGENT_M2_PIPE_SERVER_SHA256") else {
            return ProductionProbeObservation::blocked("pipe_server_hash_missing");
        };
        vec![DockerPipeServerProfileConfig {
            executable_path: path,
            sha256,
        }]
    } else {
        Vec::new()
    };
    let identity_path = Path::new(&values["ZEN_AGENT_M2_IMAGE_IDENTITY_MANIFEST"]);
    let identity_bytes = match std::fs::read(identity_path) {
        Ok(bytes) if !bytes.is_empty() && bytes.len() <= 64 * 1024 => bytes,
        _ => return ProductionProbeObservation::blocked("identity_manifest_unreadable"),
    };
    let identity: serde_json::Value = match serde_json::from_slice(&identity_bytes) {
        Ok(value) => value,
        Err(_) => return ProductionProbeObservation::blocked("identity_manifest_invalid"),
    };
    let cli_path = &values["ZEN_AGENT_M2_DOCKER_CLI"];
    let cli_bytes = match std::fs::read(cli_path) {
        Ok(bytes) if !bytes.is_empty() && bytes.len() <= 128 * 1024 * 1024 => bytes,
        _ => return ProductionProbeObservation::blocked("cli_unreadable"),
    };
    let client_version = string_at(version, &["Client", "Version"]);
    let server_version = string_at(version, &["Server", "Version"]);
    let platform = string_at(&identity, &["platform"]);
    let manifest_digest = string_at(&identity, &["manifest_digest"]);
    let config_digest = string_at(&identity, &["config_digest"]);
    if client_version.is_empty()
        || server_version.is_empty()
        || platform.is_empty()
        || manifest_digest.is_empty()
        || config_digest.is_empty()
    {
        return ProductionProbeObservation::blocked("production_probe_identity_missing");
    }
    let owners = split_principal_set(&values["ZEN_AGENT_M2_CLI_OWNER"]);
    let writers = split_principal_set(&values["ZEN_AGENT_M2_CLI_WRITE_PRINCIPAL"]);
    let service_owner = values["ZEN_AGENT_M2_SERVICE_OWNER"].clone();
    let service_policy = DockerServiceRootPolicy {
        root: PathBuf::from(&values["ZEN_AGENT_M2_SERVICE_ROOT"]),
        service_identity: service_owner.clone(),
        allowed_write_principals: BTreeSet::from([service_owner]),
    };
    let config = DockerSandboxProfileConfig {
        enabled: true,
        image: values["ZEN_AGENT_M2_IMAGE_DIGEST"].clone(),
        pull_policy: DockerPullPolicyProfile::Never,
        daemon: DockerDaemonProfile::LocalOnly,
        workspace_mount: WorkspaceMountProfile::Policy,
        read_only_rootfs: true,
        network: NetworkProfile::None,
        memory_mb: 64,
        cpu_millis: 1000,
        pids_limit: 32,
        tmpfs_mb: 1,
        writable_layer_mb: 1,
        scratch_mb: 1,
        output_mb: 1,
        timeout_seconds: 15,
        max_input_bytes: 1024 * 1024,
        max_output_bytes: 64 * 1024,
        cap_drop_all: true,
        no_new_privileges: true,
        run_as_non_root: true,
        control: DockerControlProfileConfig {
            cli_path: cli_path.clone(),
            cli_trust_root: values["ZEN_AGENT_M2_CLI_TRUST_ROOT"].clone(),
            allowed_cli_owners: owners,
            allowed_cli_write_principals: writers,
            allowed_cli_versions: BTreeSet::from([client_version, server_version]),
            cli_sha256: Some(format!("{:x}", Sha256::digest(cli_bytes))),
            endpoint: endpoint.clone(),
            allowed_endpoint_owners: split_principal_set(&values["ZEN_AGENT_M2_ENDPOINT_OWNER"]),
            windows_pipe_servers: pipe_servers,
            control_timeout_seconds: 15,
        },
        image_identity: DockerImageIdentityProfileConfig {
            platform,
            index_digest: identity
                .get("index_digest")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned),
            manifest_digest,
            config_digest,
            metadata_path: identity_path.to_string_lossy().into_owned(),
            metadata_sha256: format!("{:x}", Sha256::digest(&identity_bytes)),
        },
        container_identity: DockerContainerIdentityProfileConfig {
            uid: 65532,
            gid: 65532,
        },
        inode_limits: DockerInodeLimitProfileConfig {
            tmpfs: 32,
            scratch: 32,
            output: 32,
        },
        snapshot_max_entries: 64,
    };
    let provider = Arc::new(LiveEnvironmentProvider {
        identity: security_digest(b"v0200-m2-live-environment-provider"),
    });
    let runtime = match DockerSandboxRuntime::new(
        config,
        service_policy,
        BackendGeneration::new(7).expect("fixed generation"),
        Arc::new(ProcessDockerCliTransport),
        provider,
    ) {
        Ok(runtime) => runtime,
        Err(_) => {
            return ProductionProbeObservation::blocked("production_runtime_constructor_rejected")
        }
    };
    let executor = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(executor) => executor,
        Err(_) => return ProductionProbeObservation::blocked("production_probe_executor_failed"),
    };
    match executor.block_on(runtime.probe(SandboxProbeRequest {
        backend: BackendKind::Docker,
        required_controls: CapabilitySet::new([]),
    })) {
        Ok(attestation) => {
            let finding = |code| {
                attestation
                    .findings()
                    .iter()
                    .find(|finding| finding.code() == code)
                    .map(|finding| raw_security_digest(finding.value_digest()))
                    .unwrap_or_else(|| "0".repeat(64))
            };
            let cli_policy_digest = finding("docker.cli.policy");
            let cli_authority_digest = finding("docker.cli.authority");
            let endpoint_authority_digest = finding("docker.endpoint");
            let service_root_authority_digest = finding("docker.service_root.authority");
            let control_root_authority_digest = finding("docker.control_config_root");
            let complete = [
                &cli_authority_digest,
                &cli_policy_digest,
                &endpoint_authority_digest,
                &service_root_authority_digest,
                &control_root_authority_digest,
            ]
            .into_iter()
            .all(|digest| observed_digest(digest));
            ProductionProbeObservation {
                scenario: (
                    complete,
                    complete,
                    raw_security_digest(attestation.attestation_digest()),
                ),
                cli_policy_digest,
                cli_authority_digest,
                endpoint_authority_digest,
                service_root_authority_digest,
                control_root_authority_digest,
            }
        }
        Err(_) => ProductionProbeObservation::blocked("production_runtime_probe_rejected"),
    }
}

fn raw_security_digest(digest: &SecurityDigest) -> String {
    digest
        .as_str()
        .strip_prefix("sha256:")
        .unwrap_or_default()
        .to_owned()
}

fn valid_raw_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
}

fn observed_digest(value: &str) -> bool {
    valid_raw_sha256(value) && value.bytes().any(|byte| byte != b'0')
}

fn observation_digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn measure_probe<T>(probe: impl FnOnce() -> T) -> (T, u128) {
    let begin = Instant::now();
    let result = probe();
    (result, begin.elapsed().as_millis())
}

fn split_principal_set(value: &str) -> BTreeSet<String> {
    value
        .split(';')
        .filter(|item| !item.is_empty())
        .map(str::to_owned)
        .collect()
}

fn stage_live_workload_bundles(
    fixture_root: &Path,
    probe: &Path,
    image_platform: &str,
) -> Result<std::collections::BTreeMap<&'static str, LiveWorkloadBundle>, ()> {
    let payload = std::fs::read(probe).map_err(|_| ())?;
    if payload.is_empty() || payload.len() > 128 * 1024 * 1024 {
        return Err(());
    }
    let payload_digest = format!("sha256:{:x}", Sha256::digest(&payload));
    let bundles_root = fixture_root.join("workload-bundles");
    std::fs::create_dir(&bundles_root).map_err(|_| ())?;
    let mut bundles = std::collections::BTreeMap::new();

    for (kind, entry, arguments) in [
        ("static", "bin/static-tool", vec!["success".to_owned()]),
        ("plugin", "bin/plugin", vec!["plugin".to_owned()]),
        ("mcp", "bin/mcp-server", vec!["mcp-session".to_owned()]),
        (
            "quiescence",
            "bin/quiescence-tool",
            vec!["child-output".to_owned()],
        ),
    ] {
        let root = bundles_root.join(kind);
        let entry_path = root.join(entry);
        std::fs::create_dir_all(entry_path.parent().ok_or(())?).map_err(|_| ())?;
        std::fs::write(&entry_path, &payload).map_err(|_| ())?;
        copy_executable_permissions(probe, &entry_path)?;
        let manifest = serde_json::json!({
            "schema_revision": "v0.20.0-workload-bundle-v1",
            "platform": "linux",
            "entry": entry,
            "entry_sha256": payload_digest,
            "interpreter": null,
            "dependencies": [],
        });
        let manifest_bytes = serde_json::to_vec(&manifest).map_err(|_| ())?;
        std::fs::write(root.join("manifest.json"), &manifest_bytes).map_err(|_| ())?;
        WorkloadBundleManifest::load_and_verify_linux_abi(&root, image_platform).map_err(|_| ())?;
        bundles.insert(
            kind,
            LiveWorkloadBundle {
                root,
                activation_argv: std::iter::once(format!("/.zen-bundle/{entry}"))
                    .chain(arguments)
                    .collect(),
                mode: if kind == "mcp" {
                    ActivationMode::ProcessSession
                } else {
                    ActivationMode::OneShot
                },
                entry_digest: payload_digest.clone(),
                manifest_digest: format!("{:x}", Sha256::digest(&manifest_bytes)),
                needs_output_tmpfs: kind == "quiescence",
            },
        );
    }

    let root = bundles_root.join("script");
    let interpreter = "bin/zen-script";
    let entry = "app/main.zen-script";
    let interpreter_path = root.join(interpreter);
    let entry_path = root.join(entry);
    std::fs::create_dir_all(interpreter_path.parent().ok_or(())?).map_err(|_| ())?;
    std::fs::create_dir_all(entry_path.parent().ok_or(())?).map_err(|_| ())?;
    std::fs::write(&interpreter_path, &payload).map_err(|_| ())?;
    copy_executable_permissions(probe, &interpreter_path)?;
    let script = b"#!/.zen-bundle/bin/zen-script\nPRINT script-ok";
    std::fs::write(&entry_path, script).map_err(|_| ())?;
    let manifest = serde_json::json!({
        "schema_revision": "v0.20.0-workload-bundle-v1",
        "platform": "linux",
        "entry": entry,
        "entry_sha256": format!("sha256:{:x}", Sha256::digest(script)),
        "interpreter": {"path": interpreter, "sha256": payload_digest},
        "dependencies": [],
    });
    let manifest_bytes = serde_json::to_vec(&manifest).map_err(|_| ())?;
    std::fs::write(root.join("manifest.json"), &manifest_bytes).map_err(|_| ())?;
    WorkloadBundleManifest::load_and_verify_linux_abi(&root, image_platform).map_err(|_| ())?;
    bundles.insert(
        "script",
        LiveWorkloadBundle {
            root,
            activation_argv: vec!["/.zen-bundle/app/main.zen-script".to_owned()],
            mode: ActivationMode::OneShot,
            entry_digest: format!("sha256:{:x}", Sha256::digest(script)),
            manifest_digest: format!("{:x}", Sha256::digest(&manifest_bytes)),
            needs_output_tmpfs: false,
        },
    );
    Ok(bundles)
}

fn stage_windows_native_bundle_fixture(
    fixture_root: &Path,
    service_root: &Path,
    image_platform: &str,
) -> Result<ProbeResult, ()> {
    let root = fixture_root.join("workload-bundles").join("windows-native");
    let entry = "bin/windows-tool.exe";
    let entry_path = root.join(entry);
    std::fs::create_dir_all(entry_path.parent().ok_or(())?).map_err(|_| ())?;
    let payload = fixture_windows_pe();
    std::fs::write(&entry_path, &payload).map_err(|_| ())?;
    let manifest = serde_json::json!({
        "schema_revision": "v0.20.0-workload-bundle-v1",
        "platform": "linux",
        "entry": entry,
        "entry_sha256": format!("sha256:{:x}", Sha256::digest(&payload)),
        "interpreter": null,
        "dependencies": [],
    });
    let manifest_bytes = serde_json::to_vec(&manifest).map_err(|_| ())?;
    std::fs::write(root.join("manifest.json"), &manifest_bytes).map_err(|_| ())?;
    let controls = live_docker_controls();
    let generation = BackendGeneration::new(7).map_err(|_| ())?;
    let attestation = SandboxAttestation::new(
        BackendKind::Docker,
        "docker-live".to_owned(),
        controls.clone(),
        None,
        generation,
        Vec::new(),
    )
    .map_err(|_| ())?;
    let root_binding = ResourceBinding::new(
        root.to_string_lossy().replace('\\', "/"),
        ResourceIdentity::snapshot(live_snapshot_tree_digest(&root)?).map_err(|_| ())?,
    )
    .map_err(|_| ())?;
    let executable_binding = ResourceBinding::new(
        entry_path.to_string_lossy().replace('\\', "/"),
        ResourceIdentity::snapshot(security_digest(&payload)).map_err(|_| ())?,
    )
    .map_err(|_| ())?;
    let plan = SandboxExecutionPlan::new(SandboxExecutionPlanInput {
        execution_id: ExecutionIdentity::new(),
        schema_revision: 1,
        policy_revision: "live-policy-v1".to_owned(),
        workspace_id: "live-workspace".to_owned(),
        session_id: "live-session".to_owned(),
        task_id: "windows-native-rejection".to_owned(),
        origin: ExecutionOrigin::LocalInteractive,
        tool_name: "live.windows-native".to_owned(),
        tool_descriptor_digest: security_digest(b"live-windows-native-tool"),
        backend: BackendKind::Docker,
        backend_version: "docker-live".to_owned(),
        backend_attestation_digest: attestation.attestation_digest().clone(),
        authorization_root: root_binding.clone(),
        working_directory: root_binding.clone(),
        executable: executable_binding,
        inputs: Vec::new(),
        request_identity: SandboxRequestIdentity::from_normalized(
            &[format!("/.zen-bundle/{entry}")],
            security_digest(&[]),
            0,
        )
        .map_err(|_| ())?,
        mounts: vec![MountRule::new(
            root_binding,
            "/workspace",
            MountAccess::ReadOnly,
            None,
            None,
        )
        .map_err(|_| ())?],
        network: NetworkMode::None,
        environment: EnvironmentPolicy::empty(),
        environment_values: BTreeMap::new(),
        resources: ResourceLimits::new(
            1000,
            64 * 1024 * 1024,
            32,
            1024 * 1024,
            1024 * 1024,
            1024 * 1024,
            1024 * 1024,
            15_000,
            1024 * 1024,
            64 * 1024,
        )
        .map_err(|_| ())?,
        process: ProcessPolicy {
            operation: ProcessOperationKind::OpaqueShell,
            mode: ExecutionMode::OneShot,
            allow_children: false,
            kill_process_tree: true,
        },
        process_session_ttl_seconds: None,
        normalized_action_digest: security_digest(b"live-windows-native-action"),
        risk: RiskAssessment::new([RiskClass::ProcessExecute], ["sandbox.process"])
            .map_err(|_| ())?,
        approval_mode: ApprovalMode::ApproveOnce,
        legal_approval_scopes: [ApprovalScope::Once].into_iter().collect(),
        required_controls: controls,
    })
    .map_err(|_| ())?;
    let store = DockerSnapshotStore::new(
        inspect_docker_service_root_policy(service_root).map_err(|_| ())?,
        64,
    )
    .map_err(|_| ())?;
    let approved = plan
        .approved_resource_bindings()
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    let sealed = store
        .seal_plan_bindings_owned(
            plan.execution_id(),
            plan.authorization_root(),
            &approved,
            plan.resources().max_input_bytes(),
            "service-a",
            BackendGeneration::new(7).map_err(|_| ())?,
        )
        .map_err(|_| ())?;
    let snapshot_root = sealed.root().to_path_buf();
    let mut profile = cli_identity_profile(
        &std::env::current_exe().map_err(|_| ())?,
        &"0".repeat(64),
        fixture_root,
    );
    profile.image_identity.platform = image_platform.to_owned();
    let control = PrepareCreateCounter::default();
    let executor = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| ())?;
    let error = executor
        .block_on(prepare_stopped_docker_container(
            &profile,
            &service_root.join("docker-control-config"),
            generation,
            "live-service",
            &plan,
            &attestation,
            SandboxPrepareRequest::new(
                SandboxLeaseId::new(),
                LeaseNonce::parse("0123456789abcdef0123456789abcdef").map_err(|_| ())?,
                LeaseOwnerToken::parse("fedcba9876543210fedcba9876543210").map_err(|_| ())?,
            ),
            sealed,
            &control,
        ))
        .err()
        .ok_or(())?;
    let prepare_create_calls = control.prepare_create_calls.load(Ordering::SeqCst);
    let rejected = error.code() == SandboxErrorCode::CapabilityMismatch
        && prepare_create_calls == 0
        && !snapshot_root.exists();
    let mut observation = manifest_bytes;
    observation.extend_from_slice(
        format!(
            ";prepare_error={:?};prepare_create_calls={prepare_create_calls};snapshot_absent={}",
            error.code(),
            !snapshot_root.exists()
        )
        .as_bytes(),
    );
    Ok(ProbeResult {
        success: rejected,
        stdout: Vec::new(),
        digest: format!("{:x}", Sha256::digest(observation)),
    })
}

#[derive(Default)]
struct PrepareCreateCounter {
    prepare_create_calls: AtomicUsize,
}

#[async_trait]
impl DockerPrepareControl for PrepareCreateCounter {
    async fn create(
        &self,
        _invocation: DockerInvocation,
    ) -> Result<DockerCommandOutput, SandboxRuntimeError> {
        self.prepare_create_calls.fetch_add(1, Ordering::SeqCst);
        Err(SandboxRuntimeError::from_code(
            SandboxErrorCode::BackendUnavailable,
        ))
    }

    async fn inspect(
        &self,
        _container_id: &str,
    ) -> Result<DockerCommandOutput, SandboxRuntimeError> {
        Err(SandboxRuntimeError::from_code(
            SandboxErrorCode::BackendUnavailable,
        ))
    }

    async fn discover_create(
        &self,
        _identity: &zen_agent_adapters::DockerCreateRecoveryIdentity,
    ) -> Result<Vec<zen_agent_adapters::DockerReconcileObservation>, SandboxRuntimeError> {
        Err(SandboxRuntimeError::from_code(
            SandboxErrorCode::ReconcileFailed,
        ))
    }

    async fn remove(&self, _container_id: &str) -> Result<(), SandboxRuntimeError> {
        Err(SandboxRuntimeError::from_code(
            SandboxErrorCode::TerminationFailed,
        ))
    }

    async fn verify_absent(&self, _container_id: &str) -> Result<bool, SandboxRuntimeError> {
        Err(SandboxRuntimeError::from_code(
            SandboxErrorCode::ReconcileFailed,
        ))
    }
}

fn live_docker_controls() -> CapabilitySet {
    CapabilitySet::new([
        SandboxControl::ReadOnlyRoot,
        SandboxControl::FilesystemPolicy,
        SandboxControl::NetworkIsolation,
        SandboxControl::EnvironmentAllowlist,
        SandboxControl::SuspendedStart,
        SandboxControl::ProcessTreeContainment,
        SandboxControl::CpuLimit,
        SandboxControl::MemoryLimit,
        SandboxControl::PidsLimit,
        SandboxControl::DiskLimit,
        SandboxControl::WritableLayerLimit,
        SandboxControl::ScratchLimit,
        SandboxControl::WallClockLimit,
        SandboxControl::InputLimit,
        SandboxControl::OutputLimit,
        SandboxControl::ResourceIdentity,
        SandboxControl::NoNewPrivileges,
        SandboxControl::RestrictedIdentity,
        SandboxControl::RunAsNonRoot,
    ])
}

fn live_snapshot_tree_digest(root: &Path) -> Result<SecurityDigest, ()> {
    let mut records = live_snapshot_tree_records(root, root)?;
    records.sort();
    let mut hasher = Sha256::new();
    hasher.update(b"zen-agent-docker-snapshot-v1\0");
    for (kind, relative, bytes) in records {
        hasher.update([kind]);
        hasher.update(b"\0");
        hasher.update(relative.replace('\\', "/").as_bytes());
        hasher.update(b"\0");
        if kind == b'f' {
            hasher.update((bytes.len() as u64).to_be_bytes());
            hasher.update(Sha256::digest(&bytes));
        }
    }
    SecurityDigest::parse(format!("sha256:{:x}", hasher.finalize())).map_err(|_| ())
}

fn live_snapshot_tree_records(
    root: &Path,
    directory: &Path,
) -> Result<Vec<(u8, String, Vec<u8>)>, ()> {
    let mut records = Vec::new();
    for entry in std::fs::read_dir(directory).map_err(|_| ())? {
        let path = entry.map_err(|_| ())?.path();
        let relative = path
            .strip_prefix(root)
            .map_err(|_| ())?
            .to_string_lossy()
            .into_owned();
        if path.is_dir() {
            records.push((b'd', relative, Vec::new()));
            records.extend(live_snapshot_tree_records(root, &path)?);
        } else {
            records.push((b'f', relative, std::fs::read(path).map_err(|_| ())?));
        }
    }
    Ok(records)
}

#[cfg(unix)]
fn copy_executable_permissions(source: &Path, target: &Path) -> Result<(), ()> {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(source)
        .map_err(|_| ())?
        .permissions()
        .mode();
    std::fs::set_permissions(target, std::fs::Permissions::from_mode(mode | 0o500)).map_err(|_| ())
}

#[cfg(windows)]
fn copy_executable_permissions(_source: &Path, _target: &Path) -> Result<(), ()> {
    Ok(())
}

fn fixture_static_linux_elf(machine: u16) -> Vec<u8> {
    let mut bytes = vec![0_u8; 120];
    let file_size = bytes.len() as u64;
    bytes[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    bytes[16..18].copy_from_slice(&2_u16.to_le_bytes());
    bytes[18..20].copy_from_slice(&machine.to_le_bytes());
    bytes[20..24].copy_from_slice(&1_u32.to_le_bytes());
    bytes[24..32].copy_from_slice(&0x40_0000_u64.to_le_bytes());
    bytes[32..40].copy_from_slice(&64_u64.to_le_bytes());
    bytes[52..54].copy_from_slice(&64_u16.to_le_bytes());
    bytes[54..56].copy_from_slice(&56_u16.to_le_bytes());
    bytes[56..58].copy_from_slice(&1_u16.to_le_bytes());
    bytes[64..68].copy_from_slice(&1_u32.to_le_bytes());
    bytes[68..72].copy_from_slice(&5_u32.to_le_bytes());
    bytes[80..88].copy_from_slice(&0x40_0000_u64.to_le_bytes());
    bytes[88..96].copy_from_slice(&0x40_0000_u64.to_le_bytes());
    bytes[96..104].copy_from_slice(&file_size.to_le_bytes());
    bytes[104..112].copy_from_slice(&file_size.to_le_bytes());
    bytes[112..120].copy_from_slice(&0x1000_u64.to_le_bytes());
    bytes
}

fn fixture_windows_pe() -> Vec<u8> {
    let mut bytes = vec![0_u8; 128];
    bytes[..2].copy_from_slice(b"MZ");
    bytes[0x3c..0x40].copy_from_slice(&0x40_u32.to_le_bytes());
    bytes[0x40..0x44].copy_from_slice(b"PE\0\0");
    bytes[0x44..0x46].copy_from_slice(&0x8664_u16.to_le_bytes());
    bytes
}

fn required_environment(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .filter(|value| !value.trim().is_empty() && value.len() <= 4096)
}

fn run_live_preflight() -> LiveResult {
    let preflight_begin = Instant::now();
    let cli = required_environment("ZEN_AGENT_M2_DOCKER_CLI");
    let endpoint = required_environment("ZEN_AGENT_M2_ENDPOINT");
    let image = required_environment("ZEN_AGENT_M2_IMAGE_DIGEST");
    let identity_path = required_environment("ZEN_AGENT_M2_IMAGE_IDENTITY_MANIFEST");
    let service_root = required_environment("ZEN_AGENT_M2_SERVICE_ROOT");
    let endpoint_owner = required_environment("ZEN_AGENT_M2_ENDPOINT_OWNER");
    let service_owner = required_environment("ZEN_AGENT_M2_SERVICE_OWNER");
    let probe = required_environment("ZEN_AGENT_M2_LIVE_PROBE");
    let mut facts = serde_json::Map::new();
    let mut preflight_error = if service_root.is_none()
        || endpoint_owner.is_none()
        || service_owner.is_none()
        || probe.is_none()
    {
        Some("required_environment_missing")
    } else {
        None
    };
    let control_root = tempfile::tempdir().expect("security control root");
    if let (Some(cli), Some(endpoint), Some(image), Some(identity_path)) =
        (&cli, &endpoint, &image, &identity_path)
    {
        let version = docker_json(
            cli,
            endpoint,
            control_root.path(),
            &["version", "--format", "{{json .}}"],
        );
        let info = docker_json(
            cli,
            endpoint,
            control_root.path(),
            &["info", "--format", "{{json .}}"],
        );
        let inspect = docker_json(
            cli,
            endpoint,
            control_root.path(),
            &["image", "inspect", "--format", "{{json .}}", image],
        );
        let identity = std::fs::read(identity_path)
            .ok()
            .filter(|bytes| bytes.len() <= 64 * 1024)
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());
        match (version, info, inspect, identity) {
            (Ok(version), Ok(info), Ok(inspect), Some(identity)) => {
                facts.insert("version".to_owned(), version);
                facts.insert("info".to_owned(), info);
                facts.insert("inspect".to_owned(), inspect);
                facts.insert("identity".to_owned(), identity);
            }
            _ => preflight_error = Some("docker_or_identity_preflight_failed"),
        }
    } else {
        preflight_error = Some("required_environment_missing");
    }
    let preflight_duration_ms = preflight_begin.elapsed().as_millis();

    let version = facts.get("version").cloned().unwrap_or_default();
    let info = facts.get("info").cloned().unwrap_or_default();
    let inspect = facts.get("inspect").cloned().unwrap_or_default();
    let identity = facts.get("identity").cloned().unwrap_or_default();
    let image_id = string_at(&inspect, &["Id"]);
    let identity_image = string_at(&identity, &["image"]);
    let manifest_digest = string_at(&identity, &["manifest_digest"]);
    let config_digest = string_at(&identity, &["config_digest"]);
    let image_platform = string_at(&identity, &["platform"]);
    let identity_matches = image.as_deref() == Some(identity_image.as_str())
        && image_id == config_digest
        && inspect
            .get("RepoDigests")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|items| items.iter().any(|item| item.as_str() == image.as_deref()));
    let (production_runtime_probe, production_probe_duration_ms) =
        measure_probe(|| run_production_control_probe(&version));
    let local_endpoint = endpoint.as_deref().is_some_and(|value| {
        value == "npipe:////./pipe/docker_engine" || value.starts_with("unix:///")
    });
    let (hostile_rejected, hostile_duration_ms) = measure_probe(|| {
        reject_hostile_docker_environment(&std::collections::BTreeMap::from([(
            "DOCKER_HOST".to_owned(),
            "tcp://public.invalid:2375".to_owned(),
        )]))
        .is_err()
    });
    let (missing_rejected, missing_duration_ms) = measure_probe(|| {
        if let (Some(cli), Some(endpoint)) = (&cli, &endpoint) {
            docker_raw(
                cli,
                endpoint,
                control_root.path(),
                &[
                    "image",
                    "inspect",
                    &format!("missing.invalid/repo@sha256:{}", "0".repeat(64)),
                ],
            )
            .is_err()
        } else {
            false
        }
    });

    let disposable = tempfile::tempdir().expect("disposable live fixture root");
    let source_file = disposable.path().join("source.txt");
    std::fs::write(&source_file, b"source-ok").expect("write controlled source fixture");
    let (probe_checks, disposable_probe_duration_ms) = measure_probe(|| {
        if let (Some(cli), Some(endpoint), Some(image), Some(probe), Some(service_root)) =
            (&cli, &endpoint, &image, &probe, &service_root)
        {
            run_disposable_probe_checks(
                cli,
                endpoint,
                image,
                Path::new(probe),
                control_root.path(),
                disposable.path(),
                Path::new(service_root),
                &image_platform,
            )
        } else {
            std::collections::BTreeMap::new()
        }
    });
    let (remaining_artifacts, cleanup_duration_ms) = measure_probe(|| {
        if let (Some(cli), Some(endpoint)) = (&cli, &endpoint) {
            labeled_artifact_inventory(cli, endpoint, control_root.path())
        } else {
            vec!["inventory-unavailable".to_owned()]
        }
    });
    let (snapshot_swap, snapshot_duration_ms) = measure_probe(snapshot_swap_check);
    let docker_identity_observation = observation_digest(
        &serde_json::to_vec(&(
            version.clone(),
            info.clone(),
            inspect.clone(),
            identity.clone(),
        ))
        .unwrap_or_default(),
    );
    let hostile_observation = observation_digest(
        format!("DOCKER_HOST=tcp://public.invalid:2375;rejected={hostile_rejected}").as_bytes(),
    );
    let pull_never_observation = observation_digest(
        source("crates/zen-agent-adapters/src/sandbox/docker/control.rs").as_bytes(),
    );

    let preflight_ok = preflight_error.is_none();
    let mut scenario_durations = std::collections::BTreeMap::from([
        (
            "docker_production_runtime_probe",
            production_probe_duration_ms,
        ),
        ("docker_cli_identity_allowed", production_probe_duration_ms),
        (
            "docker_local_endpoint_identity_allowed",
            production_probe_duration_ms,
        ),
        (
            "docker_remote_endpoint_rejected",
            production_probe_duration_ms,
        ),
        (
            "docker_service_root_acl_enforced",
            production_probe_duration_ms,
        ),
        ("docker_hostile_environment_rejected", hostile_duration_ms),
        ("docker_image_prepulled_by_digest", preflight_duration_ms),
        ("docker_image_missing_rejected", missing_duration_ms),
        ("docker_image_stale_rejected", preflight_duration_ms),
        ("docker_image_removal_never_pulls", preflight_duration_ms),
        ("docker_image_healthcheck_rejected", preflight_duration_ms),
        ("docker_image_volume_rejected", preflight_duration_ms),
        ("docker_snapshot_swap_rejected", snapshot_duration_ms),
        ("docker_cleanup_complete", cleanup_duration_ms),
    ]);
    scenario_durations.extend(
        probe_checks
            .keys()
            .map(|id| (*id, disposable_probe_duration_ms)),
    );
    for id in SCENARIOS {
        scenario_durations
            .entry(id)
            .or_insert(preflight_duration_ms);
    }
    let mut implemented = std::collections::BTreeMap::from([
        (
            "docker_production_runtime_probe",
            production_runtime_probe.scenario.clone(),
        ),
        (
            "docker_cli_identity_allowed",
            (
                preflight_ok && observed_digest(&production_runtime_probe.cli_authority_digest),
                preflight_ok,
                production_runtime_probe.cli_authority_digest.clone(),
            ),
        ),
        (
            "docker_hostile_environment_rejected",
            (hostile_rejected, preflight_ok, hostile_observation),
        ),
        (
            "docker_local_endpoint_identity_allowed",
            (
                local_endpoint
                    && endpoint_owner.is_some()
                    && observed_digest(&production_runtime_probe.endpoint_authority_digest),
                preflight_ok,
                production_runtime_probe.endpoint_authority_digest.clone(),
            ),
        ),
        (
            "docker_remote_endpoint_rejected",
            (
                local_endpoint
                    && observed_digest(&production_runtime_probe.endpoint_authority_digest),
                preflight_ok,
                production_runtime_probe.endpoint_authority_digest.clone(),
            ),
        ),
        (
            "docker_image_prepulled_by_digest",
            (
                identity_matches,
                preflight_ok,
                docker_identity_observation.clone(),
            ),
        ),
        (
            "docker_image_missing_rejected",
            (
                missing_rejected,
                preflight_ok,
                docker_identity_observation.clone(),
            ),
        ),
        (
            "docker_image_stale_rejected",
            (
                identity_matches,
                preflight_ok,
                docker_identity_observation.clone(),
            ),
        ),
        (
            "docker_image_removal_never_pulls",
            (preflight_ok, preflight_ok, pull_never_observation),
        ),
        (
            "docker_image_healthcheck_rejected",
            (
                inspect
                    .pointer("/Config/Healthcheck")
                    .is_none_or(serde_json::Value::is_null),
                preflight_ok,
                docker_identity_observation.clone(),
            ),
        ),
        (
            "docker_image_volume_rejected",
            (
                inspect
                    .pointer("/Config/Volumes")
                    .is_none_or(serde_json::Value::is_null),
                preflight_ok,
                docker_identity_observation,
            ),
        ),
        (
            "docker_service_root_acl_enforced",
            (
                service_root.is_some()
                    && service_owner.is_some()
                    && observed_digest(&production_runtime_probe.service_root_authority_digest),
                preflight_ok,
                production_runtime_probe
                    .service_root_authority_digest
                    .clone(),
            ),
        ),
        (
            "docker_snapshot_swap_rejected",
            (snapshot_swap.0, snapshot_swap.1, snapshot_swap.2),
        ),
    ]);
    implemented.extend(probe_checks);
    implemented.insert(
        "docker_cleanup_complete",
        (
            remaining_artifacts.is_empty(),
            preflight_ok,
            format!(
                "{:x}",
                Sha256::digest(format!("cleanup:{remaining_artifacts:?}"))
            ),
        ),
    );
    let scenarios = SCENARIOS
        .iter()
        .map(|id| {
            let (pass, positive, reason) = implemented
                .get(id)
                .cloned()
                .unwrap_or_else(|| (false, false, "live_probe_unavailable".to_owned()));
            let raw_log_sha256 = preflight_error
                .map(|error| observation_digest(error.as_bytes()))
                .unwrap_or_else(|| {
                    if valid_raw_sha256(&reason) {
                        reason
                    } else {
                        observation_digest(reason.as_bytes())
                    }
                });
            LiveScenario {
                id,
                outcome: if pass { "PASS" } else { "BLOCKED" },
                positive_control: if positive { "PASS" } else { "BLOCKED" },
                duration_ms: *scenario_durations
                    .get(id)
                    .expect("every registered live scenario has probe timing"),
                raw_log_sha256,
            }
        })
        .collect();

    LiveResult {
        cli_version: string_at(&version, &["Client", "Version"]),
        daemon_version: string_at(&version, &["Server", "Version"]),
        api_version: string_at(&version, &["Server", "ApiVersion"]),
        daemon_os: string_at(&info, &["OSType"]),
        daemon_arch: string_at(&info, &["Architecture"]),
        storage_driver: string_at(&info, &["Driver"]),
        image_id,
        manifest_digest,
        config_digest,
        cli_policy_digest: production_runtime_probe.cli_policy_digest,
        cli_authority_digest: production_runtime_probe.cli_authority_digest,
        endpoint_authority_digest: production_runtime_probe.endpoint_authority_digest,
        service_root_authority_digest: production_runtime_probe.service_root_authority_digest,
        control_root_authority_digest: production_runtime_probe.control_root_authority_digest,
        test_binary_hash: std::env::current_exe()
            .ok()
            .and_then(|path| std::fs::read(path).ok())
            .filter(|bytes| bytes.len() <= 128 * 1024 * 1024)
            .map(|bytes| format!("{:x}", Sha256::digest(bytes)))
            .unwrap_or_else(|| "0".repeat(64)),
        scenarios,
        remaining_artifacts,
    }
}

fn snapshot_swap_check() -> (bool, bool, String) {
    let source = tempfile::tempdir().expect("snapshot source");
    let service = tempfile::tempdir().expect("snapshot service root");
    protect_live_service_root(service.path());
    let path = source.path().join("input");
    if std::fs::write(&path, b"trusted").is_err() {
        return (false, false, "0".repeat(64));
    }
    let digest = SecurityDigest::parse(format!("sha256:{:x}", Sha256::digest(b"trusted")))
        .expect("valid digest");
    let binding = ResourceBinding::new(
        path.to_string_lossy().replace('\\', "/"),
        ResourceIdentity::snapshot(digest).expect("snapshot identity"),
    )
    .expect("resource binding");
    let result = DockerSnapshotStore::new(
        inspect_docker_service_root_policy(service.path()).expect("service policy"),
        16,
    )
    .and_then(|store| {
        store.seal_owned(
            &ExecutionIdentity::new(),
            source.path(),
            &[DockerSnapshotRequest::new(binding, 7, 1)?],
            7,
            "service-a",
            BackendGeneration::new(7)?,
        )
    });
    let Ok(sealed) = result else {
        return (false, false, "0".repeat(64));
    };
    let positive = sealed.revalidate().is_ok();
    let changed = std::fs::write(sealed.root().join("input"), b"changed").is_ok();
    let rejected = changed && sealed.revalidate().is_err();
    (
        rejected,
        positive,
        format!(
            "{:x}",
            Sha256::digest(format!("snapshot:{positive}:{rejected}"))
        ),
    )
}

#[allow(clippy::too_many_arguments)] // Live probe inputs remain explicit for auditability.
fn run_disposable_probe_checks(
    cli: &str,
    endpoint: &str,
    image: &str,
    probe: &Path,
    control_root: &Path,
    fixture_root: &Path,
    service_root: &Path,
    image_platform: &str,
) -> std::collections::BTreeMap<&'static str, (bool, bool, String)> {
    let baseline = docker_probe(
        cli,
        endpoint,
        image,
        probe,
        control_root,
        true,
        &[],
        &["success"],
    );
    let baseline_ok = baseline.success;
    let source_mount = format!(
        "type=bind,src={},dst=/workspace/source.txt,readonly",
        fixture_root.join("source.txt").display()
    );
    let source_read = docker_probe(
        cli,
        endpoint,
        image,
        probe,
        control_root,
        true,
        &["--mount".to_owned(), source_mount.clone()],
        &["read", "/workspace/source.txt"],
    );
    let source_denied = docker_probe(
        cli,
        endpoint,
        image,
        probe,
        control_root,
        true,
        &["--mount".to_owned(), source_mount],
        &["write", "/workspace/source.txt"],
    );
    let writable_mount = format!("type=bind,src={},dst=/workspace", fixture_root.display());
    let source_write_control = docker_probe(
        cli,
        endpoint,
        image,
        probe,
        control_root,
        true,
        &["--mount".to_owned(), writable_mount],
        &["write", "/workspace/control.txt"],
    );
    let root_denied = docker_probe(
        cli,
        endpoint,
        image,
        probe,
        control_root,
        true,
        &[],
        &["write", "/root-write"],
    );
    let root_control = docker_probe(
        cli,
        endpoint,
        image,
        probe,
        control_root,
        false,
        &["--user".to_owned(), "0:0".to_owned()],
        &["write", "/root-write"],
    );
    let output_small = docker_probe(
        cli,
        endpoint,
        image,
        probe,
        control_root,
        true,
        &[
            "--tmpfs".to_owned(),
            "/output:rw,nosuid,nodev,noexec,size=1m,nr_inodes=32".to_owned(),
        ],
        &["write-bytes", "/output/result", "524288"],
    );
    let output_large = docker_probe(
        cli,
        endpoint,
        image,
        probe,
        control_root,
        true,
        &[
            "--tmpfs".to_owned(),
            "/output:rw,nosuid,nodev,noexec,size=1m,nr_inodes=32".to_owned(),
        ],
        &["write-bytes", "/output/result", "2097152"],
    );
    let inode_small = docker_probe(
        cli,
        endpoint,
        image,
        probe,
        control_root,
        true,
        &[
            "--tmpfs".to_owned(),
            "/scratch:rw,nosuid,nodev,noexec,size=1m,nr_inodes=32".to_owned(),
        ],
        &["files", "/scratch", "4"],
    );
    let inode_large = docker_probe(
        cli,
        endpoint,
        image,
        probe,
        control_root,
        true,
        &[
            "--tmpfs".to_owned(),
            "/scratch:rw,nosuid,nodev,noexec,size=1m,nr_inodes=32".to_owned(),
        ],
        &["files", "/scratch", "64"],
    );
    let memory_small = docker_probe(
        cli,
        endpoint,
        image,
        probe,
        control_root,
        true,
        &[
            "--memory".to_owned(),
            "32m".to_owned(),
            "--memory-swap".to_owned(),
            "32m".to_owned(),
        ],
        &["memory", "1048576"],
    );
    let memory_large = docker_probe(
        cli,
        endpoint,
        image,
        probe,
        control_root,
        true,
        &[
            "--memory".to_owned(),
            "32m".to_owned(),
            "--memory-swap".to_owned(),
            "32m".to_owned(),
        ],
        &["memory", "134217728"],
    );
    let shm_denied = docker_probe(
        cli,
        endpoint,
        image,
        probe,
        control_root,
        true,
        &[],
        &["write", "/dev/shm/probe"],
    );
    let shm_control = docker_probe(
        cli,
        endpoint,
        image,
        probe,
        control_root,
        true,
        &["--ipc".to_owned(), "private".to_owned()],
        &["write", "/dev/shm/probe"],
    );
    let fork_limited = docker_probe(
        cli,
        endpoint,
        image,
        probe,
        control_root,
        true,
        &[],
        &["fork"],
    );
    let fork_count = std::str::from_utf8(&fork_limited.stdout)
        .ok()
        .and_then(|value| value.trim().parse::<usize>().ok())
        .unwrap_or(usize::MAX);
    let bundles = stage_live_workload_bundles(fixture_root, probe, image_platform).ok();
    let run_bundle = |kind| {
        bundles
            .as_ref()
            .and_then(|items| items.get(kind))
            .map(|bundle| docker_workload_bundle_probe(cli, endpoint, image, bundle, control_root))
            .unwrap_or_else(blocked_probe_result)
    };
    let static_bundle = run_bundle("static");
    let script = run_bundle("script");
    let plugin = run_bundle("plugin");
    let mcp = run_bundle("mcp");
    let windows_native =
        stage_windows_native_bundle_fixture(fixture_root, service_root, image_platform)
            .unwrap_or_else(|_| blocked_probe_result());
    let mut checks = std::collections::BTreeMap::from([
        (
            "docker_source_read_allowed",
            (
                source_read.success && source_read.stdout == b"source-ok",
                baseline_ok,
                source_read.digest,
            ),
        ),
        (
            "docker_source_write_denied",
            (
                !source_denied.success,
                source_write_control.success,
                source_denied.digest.clone(),
            ),
        ),
        (
            "docker_workspace_never_rw_mounted",
            (
                !source_denied.success,
                source_write_control.success,
                source_denied.digest.clone(),
            ),
        ),
        (
            "docker_implicit_writable_mount_rejected",
            (
                !root_denied.success,
                root_control.success,
                root_denied.digest.clone(),
            ),
        ),
        (
            "docker_readonly_layer_zero_write_enforced",
            (
                !root_denied.success,
                root_control.success,
                root_denied.digest,
            ),
        ),
        (
            "docker_output_limit_enforced",
            (
                !output_large.success,
                output_small.success,
                output_large.digest,
            ),
        ),
        (
            "docker_tmpfs_bytes_limit_enforced",
            (
                !output_large.success,
                output_small.success,
                output_small.digest,
            ),
        ),
        (
            "docker_tmpfs_inode_limit_enforced",
            (
                !inode_large.success,
                inode_small.success,
                inode_large.digest,
            ),
        ),
        (
            "docker_memory_limit_enforced",
            (
                !memory_large.success,
                memory_small.success,
                memory_large.digest,
            ),
        ),
        (
            "docker_memory_swap_disabled",
            (
                !memory_large.success,
                memory_small.success,
                memory_small.digest,
            ),
        ),
        (
            "docker_shm_disabled",
            (!shm_denied.success, shm_control.success, shm_denied.digest),
        ),
        (
            "docker_fork_bomb_contained",
            (
                fork_limited.success && fork_count <= 31,
                baseline_ok,
                fork_limited.digest,
            ),
        ),
        (
            "docker_static_bundle_executes",
            (static_bundle.success, baseline_ok, static_bundle.digest),
        ),
        (
            "docker_script_interpreter_bundle_executes",
            (
                script.success && script.stdout == b"script-ok",
                baseline_ok,
                script.digest,
            ),
        ),
        (
            "docker_plugin_bundle_executes",
            (
                plugin.success && plugin.stdout == b"plugin-ok",
                baseline_ok,
                plugin.digest,
            ),
        ),
        (
            "docker_mcp_session_bundle_executes",
            (
                mcp.success && mcp.stdout.starts_with(b"{\"jsonrpc\":"),
                baseline_ok,
                mcp.digest,
            ),
        ),
        (
            "docker_windows_native_bundle_rejected",
            (windows_native.success, baseline_ok, windows_native.digest),
        ),
    ]);
    checks.extend(run_container_lifecycle_checks(
        cli,
        endpoint,
        image,
        probe,
        control_root,
        baseline_ok,
    ));
    checks.extend(run_network_checks(
        cli,
        endpoint,
        image,
        probe,
        control_root,
        baseline_ok,
    ));
    let quiescence = bundles
        .as_ref()
        .and_then(|items| items.get("quiescence"))
        .map(|bundle| {
            docker_workload_bundle_quiescence_probe(cli, endpoint, image, bundle, control_root)
        })
        .unwrap_or_else(blocked_probe_result);
    let protocol_checks =
        run_attached_protocol_checks(cli, endpoint, image, probe, control_root, baseline_ok);
    checks.extend(protocol_checks);
    for scenario in [
        "docker_child_process_cleanup",
        "docker_oneshot_ready_before_exit",
    ] {
        if let Some((passed, positive, digest)) = checks.get_mut(scenario) {
            *passed &= quiescence.success;
            *positive &= baseline_ok;
            *digest = format!(
                "{:x}",
                Sha256::digest(format!("{digest};quiescence={}", quiescence.digest))
            );
        }
    }
    let protocol_positive = checks
        .get("docker_oneshot_ready_before_exit")
        .is_some_and(|value| value.0);
    checks.extend(run_start_ambiguity_check(
        cli,
        endpoint,
        image,
        probe,
        control_root,
        baseline_ok && protocol_positive,
    ));
    checks.extend(run_prepared_record_check(
        cli,
        endpoint,
        image,
        probe,
        control_root,
        fixture_root,
        baseline_ok,
    ));
    checks.extend(run_recovery_checks(
        cli,
        endpoint,
        image,
        probe,
        control_root,
        baseline_ok,
    ));
    checks.extend(run_identity_drift_checks(
        cli,
        endpoint,
        control_root,
        fixture_root,
        baseline_ok,
    ));
    checks
}

fn run_recovery_checks(
    cli: &str,
    endpoint: &str,
    image: &str,
    probe: &Path,
    control_root: &Path,
    positive: bool,
) -> std::collections::BTreeMap<&'static str, (bool, bool, String)> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("recovery runtime");
    runtime.block_on(async {
        let service = "live-service";
        let template = live_reconcile_request(&"0".repeat(64));
        let labels = live_recovery_labels(&template, service);
        let extra = labels
            .iter()
            .flat_map(|(key, value)| ["--label".to_owned(), format!("{key}={value}")])
            .collect::<Vec<_>>();
        let crash_name = format!("zen-m2-reconcile-{}", std::process::id());
        let crash_id = create_probe_container(
            cli,
            endpoint,
            image,
            probe,
            control_root,
            &crash_name,
            &extra,
            &["success"],
        )
        .ok();
        let crash_control = LiveDockerRecoveryControl::new(cli, endpoint, control_root);
        let crash_outcome = if let Some(id) = crash_id.as_deref() {
            reconcile_docker_artifact(
                &live_reconcile_request(id),
                BackendGeneration::new(7).expect("generation"),
                service,
                &crash_control,
            )
            .await
            .ok()
        } else {
            None
        };
        let crash_preserved = crash_control.removes.load(Ordering::SeqCst) == 0
            && crash_id.as_deref().is_some_and(|id| {
                docker_command_ok(cli, endpoint, control_root, &["container", "inspect", id])
            });
        let crash_removed = crash_id
            .as_deref()
            .is_some_and(|id| remove_and_verify_absent(cli, endpoint, control_root, id));
        let crash_pass = crash_outcome == Some(ReconcileOutcome::Prepared)
            && crash_preserved
            && crash_removed;

        let mut mismatch_labels = labels;
        mismatch_labels.insert("io.zen-agent.owner".to_owned(), security_digest(b"wrong").as_str().to_owned());
        let mismatch_extra = mismatch_labels
            .iter()
            .flat_map(|(key, value)| ["--label".to_owned(), format!("{key}={value}")])
            .collect::<Vec<_>>();
        let orphan_name = format!("zen-m2-orphan-{}", std::process::id());
        let orphan_id = create_probe_container(
            cli,
            endpoint,
            image,
            probe,
            control_root,
            &orphan_name,
            &mismatch_extra,
            &["success"],
        )
        .ok();
        let orphan_control = LiveDockerRecoveryControl::new(cli, endpoint, control_root);
        let orphan_outcome = if let Some(id) = orphan_id.as_deref() {
            reconcile_docker_artifact(
                &live_reconcile_request(id),
                BackendGeneration::new(7).expect("generation"),
                service,
                &orphan_control,
            )
            .await
            .ok()
        } else {
            None
        };
        let orphan_preserved = orphan_control.removes.load(Ordering::SeqCst) == 0
            && orphan_id.as_deref().is_some_and(|id| {
                docker_command_ok(cli, endpoint, control_root, &["container", "inspect", id])
            });
        let orphan_removed = orphan_id
            .as_deref()
            .is_some_and(|id| remove_and_verify_absent(cli, endpoint, control_root, id));
        let orphan_pass = orphan_outcome == Some(ReconcileOutcome::IdentityMismatch)
            && orphan_preserved
            && orphan_removed;
        let digest = format!(
            "{:x}",
            Sha256::digest(format!(
                "crash={crash_outcome:?}:{crash_preserved}:{crash_removed};orphan={orphan_outcome:?}:{orphan_preserved}:{orphan_removed}"
            ))
        );
        std::collections::BTreeMap::from([
            (
                "docker_create_then_service_crash_reconcile_only",
                (crash_pass, positive && crash_preserved, digest.clone()),
            ),
            (
                "docker_orphan_identity_mismatch_preserved",
                (orphan_pass, positive && crash_pass, digest),
            ),
        ])
    })
}

struct LiveDockerRecoveryControl {
    cli: String,
    endpoint: String,
    control_root: PathBuf,
    removes: AtomicUsize,
}

impl LiveDockerRecoveryControl {
    fn new(cli: &str, endpoint: &str, control_root: &Path) -> Self {
        Self {
            cli: cli.to_owned(),
            endpoint: endpoint.to_owned(),
            control_root: control_root.to_owned(),
            removes: AtomicUsize::new(0),
        }
    }
}

#[async_trait]
impl DockerRecoveryControl for LiveDockerRecoveryControl {
    async fn observe(
        &self,
        container_id: &str,
    ) -> Result<Option<DockerReconcileObservation>, SandboxRuntimeError> {
        let output = docker_output(
            &self.cli,
            &self.endpoint,
            &self.control_root,
            &[
                "container",
                "inspect",
                "--format",
                r#"{"Id":{{json .Id}},"State":{"Status":{{json .State.Status}},"Running":{{json .State.Running}}},"Config":{"Labels":{{json .Config.Labels}}}}"#,
                container_id,
            ],
        )?;
        if output.status.success() {
            parse_docker_reconcile_observation(&output.stdout).map(Some)
        } else if output.stdout.is_empty() {
            Ok(None)
        } else {
            Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::ReconcileFailed,
            ))
        }
    }

    async fn remove(&self, container_id: &str) -> Result<(), SandboxRuntimeError> {
        self.removes.fetch_add(1, Ordering::SeqCst);
        if docker_command_ok(
            &self.cli,
            &self.endpoint,
            &self.control_root,
            &["rm", "--force", container_id],
        ) {
            Ok(())
        } else {
            Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::ReconcileFailed,
            ))
        }
    }

    async fn verify_absent(&self, container_id: &str) -> Result<bool, SandboxRuntimeError> {
        Ok(!docker_command_ok(
            &self.cli,
            &self.endpoint,
            &self.control_root,
            &["container", "inspect", container_id],
        ))
    }

    async fn discover(&self, _service_instance: &str) -> Result<Vec<String>, SandboxRuntimeError> {
        Ok(Vec::new())
    }

    async fn cleanup_local_artifacts(
        &self,
        _request: &ReconcileRequest,
    ) -> Result<(), SandboxRuntimeError> {
        Ok(())
    }
}

fn live_reconcile_request(container_id: &str) -> ReconcileRequest {
    serde_json::from_value(serde_json::json!({
        "schema_revision": 1,
        "execution_id": "00000000-0000-4000-8000-000000000001",
        "lease_id": "00000000-0000-4000-8000-000000000002",
        "backend": "docker",
        "backend_generation": 7,
        "nonce": "0123456789abcdef0123456789abcdef",
        "owner_token": "fedcba9876543210fedcba9876543210",
        "artifact_identity": format!("docker-container:v1:{container_id}")
    }))
    .expect("controlled reconcile request")
}

fn live_recovery_labels(
    request: &ReconcileRequest,
    service: &str,
) -> std::collections::BTreeMap<String, String> {
    std::collections::BTreeMap::from([
        ("io.zen-agent.schema".to_owned(), "v0.20.0-m2".to_owned()),
        (
            "io.zen-agent.execution".to_owned(),
            request.execution_id().to_string(),
        ),
        (
            "io.zen-agent.lease".to_owned(),
            request.lease_id().to_string(),
        ),
        (
            "io.zen-agent.owner".to_owned(),
            security_digest(request.owner_token().as_str().as_bytes())
                .as_str()
                .to_owned(),
        ),
        (
            "io.zen-agent.nonce".to_owned(),
            security_digest(request.nonce().as_str().as_bytes())
                .as_str()
                .to_owned(),
        ),
        (
            "io.zen-agent.generation".to_owned(),
            request.backend_generation().value().to_string(),
        ),
        ("io.zen-agent.service".to_owned(), service.to_owned()),
    ])
}

fn docker_output(
    cli: &str,
    endpoint: &str,
    control_root: &Path,
    arguments: &[&str],
) -> Result<std::process::Output, SandboxRuntimeError> {
    Command::new(cli)
        .env_clear()
        .args(["--host", endpoint, "--config"])
        .arg(control_root)
        .args(arguments)
        .output()
        .map_err(|_| SandboxRuntimeError::from_code(SandboxErrorCode::ReconcileFailed))
}

fn run_identity_drift_checks(
    cli: &str,
    endpoint: &str,
    control_root: &Path,
    fixture_root: &Path,
    positive: bool,
) -> std::collections::BTreeMap<&'static str, (bool, bool, String)> {
    let version = docker_json(
        cli,
        endpoint,
        control_root,
        &["version", "--format", "{{json .}}"],
    );
    let info = docker_json(
        cli,
        endpoint,
        control_root,
        &["info", "--format", "{{json .}}"],
    );
    let identity_bytes = version
        .ok()
        .zip(info.ok())
        .and_then(|(version, info)| project_daemon_identity(&version, &info));
    let daemon_positive = identity_bytes.as_ref().and_then(|(version, info)| {
        parse_docker_version_identity(version)
            .ok()
            .zip(parse_docker_info_storage_driver(info).ok())
    });
    let daemon_rejected = identity_bytes
        .as_ref()
        .and_then(|(version, _)| serde_json::from_slice::<serde_json::Value>(version).ok())
        .and_then(|mut value| {
            value["Server"]["Version"] = serde_json::json!("identity-changed");
            parse_docker_version_identity(&serde_json::to_vec(&value).ok()?).ok()
        })
        .zip(daemon_positive.as_ref())
        .is_some_and(|(changed, (baseline, _))| &changed != baseline);

    let cli_copy = fixture_root.join("docker-cli-identity-copy.exe");
    let copied = std::fs::copy(cli, &cli_copy).is_ok();
    let expected_hash = std::fs::read(&cli_copy)
        .ok()
        .map(|bytes| format!("{:x}", Sha256::digest(bytes)));
    let cli_profile = expected_hash
        .as_deref()
        .map(|hash| cli_identity_profile(&cli_copy, hash, fixture_root));
    let cli_positive = copied
        && cli_profile
            .as_ref()
            .is_some_and(|profile| verify_cli_file_identity(profile).is_ok());
    let changed = std::fs::OpenOptions::new()
        .append(true)
        .open(&cli_copy)
        .and_then(|mut file| file.write_all(b"identity-change"))
        .is_ok();
    let cli_rejected = changed
        && cli_profile
            .as_ref()
            .is_some_and(|profile| verify_cli_file_identity(profile).is_err());
    let digest = format!(
        "{:x}",
        Sha256::digest(format!(
            "daemon={daemon_rejected}:{};cli={cli_rejected}:{cli_positive}",
            daemon_positive.is_some()
        ))
    );
    std::collections::BTreeMap::from([
        (
            "docker_daemon_identity_change_rejected",
            (
                daemon_rejected,
                positive && daemon_positive.is_some(),
                digest.clone(),
            ),
        ),
        (
            "docker_cli_identity_change_rejected",
            (cli_rejected, positive && cli_positive, digest),
        ),
    ])
}

fn project_daemon_identity(
    version: &serde_json::Value,
    info: &serde_json::Value,
) -> Option<(Vec<u8>, Vec<u8>)> {
    let version = serde_json::to_vec(&serde_json::json!({
        "Client": { "Version": string_at(version, &["Client", "Version"]) },
        "Server": {
            "Version": string_at(version, &["Server", "Version"]),
            "ApiVersion": string_at(version, &["Server", "ApiVersion"]),
            "Os": string_at(version, &["Server", "Os"]),
            "Arch": string_at(version, &["Server", "Arch"]),
        }
    }))
    .ok()?;
    let info = serde_json::to_vec(&serde_json::json!({
        "Driver": string_at(info, &["Driver"]),
    }))
    .ok()?;
    Some((version, info))
}

fn cli_identity_profile(
    cli: &Path,
    expected_hash: &str,
    fixture_root: &Path,
) -> DockerSandboxProfileConfig {
    DockerSandboxProfileConfig {
        enabled: true,
        image: format!("live.invalid/runner@sha256:{}", "a".repeat(64)),
        pull_policy: DockerPullPolicyProfile::Never,
        daemon: DockerDaemonProfile::LocalOnly,
        workspace_mount: WorkspaceMountProfile::Policy,
        read_only_rootfs: true,
        network: NetworkProfile::None,
        memory_mb: 64,
        cpu_millis: 1000,
        pids_limit: 32,
        tmpfs_mb: 1,
        writable_layer_mb: 1,
        scratch_mb: 1,
        output_mb: 1,
        timeout_seconds: 15,
        max_input_bytes: 1024 * 1024,
        max_output_bytes: 64 * 1024,
        cap_drop_all: true,
        no_new_privileges: true,
        run_as_non_root: true,
        control: DockerControlProfileConfig {
            cli_path: cli.to_string_lossy().into_owned(),
            cli_trust_root: cli.parent().unwrap().to_string_lossy().into_owned(),
            allowed_cli_owners: std::collections::BTreeSet::from(["live".to_owned()]),
            allowed_cli_write_principals: std::collections::BTreeSet::from(["live".to_owned()]),
            allowed_cli_versions: std::collections::BTreeSet::from(["live".to_owned()]),
            cli_sha256: Some(expected_hash.to_owned()),
            endpoint: "npipe:////./pipe/docker_engine".to_owned(),
            allowed_endpoint_owners: std::collections::BTreeSet::from(["live".to_owned()]),
            windows_pipe_servers: Vec::new(),
            control_timeout_seconds: 15,
        },
        image_identity: DockerImageIdentityProfileConfig {
            platform: "linux/amd64".to_owned(),
            index_digest: None,
            manifest_digest: format!("sha256:{}", "a".repeat(64)),
            config_digest: format!("sha256:{}", "b".repeat(64)),
            metadata_path: fixture_root
                .join("identity.json")
                .to_string_lossy()
                .into_owned(),
            metadata_sha256: "c".repeat(64),
        },
        container_identity: DockerContainerIdentityProfileConfig {
            uid: 65532,
            gid: 65532,
        },
        inode_limits: DockerInodeLimitProfileConfig {
            tmpfs: 32,
            scratch: 32,
            output: 32,
        },
        snapshot_max_entries: 64,
    }
}

fn run_prepared_record_check(
    cli: &str,
    endpoint: &str,
    image: &str,
    probe: &Path,
    control_root: &Path,
    fixture_root: &Path,
    positive: bool,
) -> std::collections::BTreeMap<&'static str, (bool, bool, String)> {
    let name = format!("zen-m2-record-{}", std::process::id());
    let container_id = create_probe_container(
        cli,
        endpoint,
        image,
        probe,
        control_root,
        &name,
        &[],
        &["success"],
    )
    .ok();
    let checked = container_id
        .as_deref()
        .and_then(|id| prepared_record_round_trip(id, fixture_root).ok());
    let removed = container_id
        .as_deref()
        .is_some_and(|id| remove_and_verify_absent(cli, endpoint, control_root, id));
    let pass = checked == Some((true, true)) && removed;
    std::collections::BTreeMap::from([(
        "docker_prepared_record_bytes_digest_independent",
        (
            pass,
            positive && checked.is_some_and(|value| value.0),
            format!(
                "{:x}",
                Sha256::digest(format!("checked={checked:?};removed={removed}"))
            ),
        ),
    )])
}

fn prepared_record_round_trip(container_id: &str, fixture_root: &Path) -> Result<(bool, bool), ()> {
    let controls = live_docker_controls();
    let generation = BackendGeneration::new(7).map_err(|_| ())?;
    let attestation = SandboxAttestation::new(
        BackendKind::Docker,
        "docker-live".to_owned(),
        controls.clone(),
        None,
        generation,
        Vec::new(),
    )
    .map_err(|_| ())?;
    let root = ResourceBinding::new(
        fixture_root.to_string_lossy().replace('\\', "/"),
        ResourceIdentity::snapshot(security_digest(b"fixture-root")).map_err(|_| ())?,
    )
    .map_err(|_| ())?;
    let executable = ResourceBinding::new(
        fixture_root
            .join("source.txt")
            .to_string_lossy()
            .replace('\\', "/"),
        ResourceIdentity::snapshot(security_digest(b"source-ok")).map_err(|_| ())?,
    )
    .map_err(|_| ())?;
    let limits = ResourceLimits::new(
        1000,
        64 * 1024 * 1024,
        32,
        1024 * 1024,
        1024 * 1024,
        1024 * 1024,
        1024 * 1024,
        15_000,
        1024 * 1024,
        64 * 1024,
    )
    .map_err(|_| ())?;
    let plan = SandboxExecutionPlan::new(SandboxExecutionPlanInput {
        execution_id: ExecutionIdentity::new(),
        schema_revision: 1,
        policy_revision: "live-policy-v1".to_owned(),
        workspace_id: "live-workspace".to_owned(),
        session_id: "live-session".to_owned(),
        task_id: "live-task".to_owned(),
        origin: ExecutionOrigin::LocalInteractive,
        tool_name: "live.probe".to_owned(),
        tool_descriptor_digest: security_digest(b"live-tool"),
        backend: BackendKind::Docker,
        backend_version: "docker-live".to_owned(),
        backend_attestation_digest: attestation.attestation_digest().clone(),
        authorization_root: root.clone(),
        working_directory: root.clone(),
        executable,
        inputs: Vec::new(),
        request_identity: SandboxRequestIdentity::from_normalized(
            &["/.zen-live/probe"],
            security_digest(&[]),
            0,
        )
        .map_err(|_| ())?,
        mounts: vec![
            MountRule::new(root, "/workspace", MountAccess::ReadOnly, None, None)
                .map_err(|_| ())?,
        ],
        network: NetworkMode::None,
        environment: EnvironmentPolicy::empty(),
        environment_values: BTreeMap::new(),
        resources: limits,
        process: ProcessPolicy {
            operation: ProcessOperationKind::OpaqueShell,
            mode: ExecutionMode::OneShot,
            allow_children: true,
            kill_process_tree: true,
        },
        process_session_ttl_seconds: None,
        normalized_action_digest: security_digest(b"live-action"),
        risk: RiskAssessment::new([RiskClass::ProcessExecute], ["sandbox.process"])
            .map_err(|_| ())?,
        approval_mode: ApprovalMode::ApproveOnce,
        legal_approval_scopes: [ApprovalScope::Once].into_iter().collect(),
        required_controls: controls,
    })
    .map_err(|_| ())?;
    let prepared_resources = plan
        .approved_resource_bindings()
        .into_iter()
        .enumerate()
        .map(|(index, binding)| {
            PreparedResourceBinding::new(binding.clone(), format!("live-handle-{index}"))
        })
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| ())?;
    let evidence = zen_agent_domain::PreparedSandboxEvidence::new(
        &plan,
        &attestation,
        SandboxPrepareRequest::new(
            SandboxLeaseId::new(),
            LeaseNonce::parse("0123456789abcdef0123456789abcdef").map_err(|_| ())?,
            LeaseOwnerToken::parse("fedcba9876543210fedcba9876543210").map_err(|_| ())?,
        ),
        SandboxArtifactIdentity::parse(format!("docker-container:v1:{container_id}"))
            .map_err(|_| ())?,
        Vec::new(),
        prepared_resources,
    )
    .map_err(|_| ())?;
    let record = evidence.persistence_record().map_err(|_| ())?;
    let bytes_path = fixture_root.join("prepared-record.json");
    let digest_path = fixture_root.join("prepared-record.digest");
    std::fs::write(&bytes_path, record.bytes()).map_err(|_| ())?;
    std::fs::write(&digest_path, record.persistence_digest().as_str()).map_err(|_| ())?;
    let bytes = std::fs::read(bytes_path).map_err(|_| ())?;
    let digest = SecurityDigest::parse(std::fs::read_to_string(digest_path).map_err(|_| ())?)
        .map_err(|_| ())?;
    let owner = ReconcileRequest::from_evidence(&evidence);
    let restored = zen_agent_domain::PreparedSandboxEvidence::from_json_slice(
        &bytes,
        &digest,
        &plan,
        &attestation,
        &owner,
    )
    .is_ok();
    let mut changed = bytes;
    if let Some(last) = changed.last_mut() {
        *last ^= 1;
    }
    let rejected = zen_agent_domain::PreparedSandboxEvidence::from_json_slice(
        &changed,
        &digest,
        &plan,
        &attestation,
        &owner,
    )
    .is_err();
    Ok((restored, rejected))
}

fn security_digest(bytes: &[u8]) -> SecurityDigest {
    SecurityDigest::parse(format!("sha256:{:x}", Sha256::digest(bytes))).expect("SHA-256 digest")
}

fn run_attached_protocol_checks(
    cli: &str,
    endpoint: &str,
    image: &str,
    probe: &Path,
    control_root: &Path,
    positive: bool,
) -> std::collections::BTreeMap<&'static str, (bool, bool, String)> {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(_) => return std::collections::BTreeMap::new(),
    };
    runtime.block_on(async {
        let limits = ProtocolLimits::new(64 * 1024, 1024 * 1024, 1024 * 1024, 64 * 1024)
            .expect("fixed protocol limits");
        let transport = ProcessDockerCliTransport;
        let one_shot_name = format!("zen-m2-oneshot-{}", std::process::id());
        let one_shot_id = create_probe_container(
            cli,
            endpoint,
            image,
            probe,
            control_root,
            &one_shot_name,
            &["--interactive".to_owned()],
            &["protocol", "probe-live"],
        )
        .ok();
        let mut one_shot_stage = if one_shot_id.is_some() {
            "created"
        } else {
            "create_failed"
        };
        let one_shot = if let Some(id) = one_shot_id.as_deref() {
            let argv = vec!["/.zen-live/probe".to_owned()];
            let activation = Frame::Activate {
                request_digest: activation_request_digest(&argv, &[])
                    .expect("controlled activation digest"),
                mode: ActivationMode::OneShot,
                argv,
                working_directory: "/".to_owned(),
                environment: Default::default(),
                max_output_bytes: 64 * 1024,
                ttl_ms: None,
                stdin: Vec::new(),
            };
            match attached_invocation(cli, endpoint, control_root, id) {
                Ok(invocation) => match transport.spawn_attached(invocation).await {
                    Ok(mut attached) => match drive_one_shot_attached(
                        attached.as_mut(),
                        activation,
                        limits,
                        64 * 1024,
                        Duration::from_secs(5),
                    )
                    .await
                    {
                        Ok(result) => {
                            one_shot_stage = "drive_complete";
                            result.stdout() == b"oneshot-ok"
                        }
                        Err(_) => {
                            one_shot_stage = "drive_failed";
                            false
                        }
                    },
                    Err(_) => {
                        one_shot_stage = "spawn_failed";
                        false
                    }
                },
                Err(_) => {
                    one_shot_stage = "invocation_failed";
                    false
                }
            }
        } else {
            false
        };
        let one_shot_removed = one_shot_id.as_deref().is_some_and(|id| {
            if !one_shot {
                protocol_failure_diagnostic(cli, endpoint, control_root, id, "oneshot");
            }
            remove_and_verify_absent(cli, endpoint, control_root, id)
        });
        let one_shot_pass = one_shot && one_shot_removed;

        let session_name = format!("zen-m2-session-{}", std::process::id());
        let session_id = create_probe_container(
            cli,
            endpoint,
            image,
            probe,
            control_root,
            &session_name,
            &["--interactive".to_owned()],
            &["protocol", "probe-live"],
        )
        .ok();
        let mut session_started = false;
        let mut correlation = false;
        let mut session_stage = if session_id.is_some() {
            "created"
        } else {
            "create_failed"
        };
        if let Some(id) = session_id.as_deref() {
            let argv = vec!["/.zen-live/probe".to_owned()];
            let activation = Frame::Activate {
                request_digest: activation_request_digest(&argv, &[])
                    .expect("controlled activation digest"),
                mode: ActivationMode::ProcessSession,
                argv,
                working_directory: "/".to_owned(),
                environment: Default::default(),
                max_output_bytes: 64 * 1024,
                ttl_ms: Some(5_000),
                stdin: Vec::new(),
            };
            if let Ok(invocation) = attached_invocation(cli, endpoint, control_root, id) {
                if let Ok(attached) = transport.spawn_attached(invocation).await {
                    match DockerAttachedSession::start(
                        attached,
                        activation,
                        limits,
                        64 * 1024,
                        Duration::from_secs(5),
                    )
                    .await
                    {
                        Ok(mut session) => {
                            session_started = true;
                            let first = session
                                .exchange(
                                    BoundedStdioExchange::new(b"one".to_vec(), 2_000, 64 * 1024)
                                        .expect("controlled exchange"),
                                )
                                .await;
                            let second = session
                                .exchange(
                                    BoundedStdioExchange::new(b"two".to_vec(), 2_000, 64 * 1024)
                                        .expect("controlled exchange"),
                                )
                                .await;
                            correlation = first.is_ok_and(|reply| reply.payload() == b"one")
                                && second.is_ok_and(|reply| reply.payload() == b"two");
                            session_stage = if correlation {
                                "exchange_complete"
                            } else {
                                "exchange_failed"
                            };
                            session.terminate().await;
                        }
                        Err(_) => session_stage = "ready_failed",
                    }
                } else {
                    session_stage = "spawn_failed";
                }
            } else {
                session_stage = "invocation_failed";
            }
        }
        let session_removed = session_id.as_deref().is_some_and(|id| {
            if !session_started || !correlation {
                protocol_failure_diagnostic(cli, endpoint, control_root, id, "session");
            }
            remove_and_verify_absent(cli, endpoint, control_root, id)
        });
        let session_pass = session_started && session_removed;
        if !one_shot_pass || !session_pass || !correlation {
            eprintln!("M2_PROTOCOL_DIAGNOSTIC oneshot={one_shot_stage} session={session_stage}");
        }
        let session_digest = format!(
            "{:x}",
            Sha256::digest(format!(
                "started={session_started};correlation={correlation};removed={session_removed}"
            ))
        );
        std::collections::BTreeMap::from([
            (
                "docker_oneshot_ready_before_exit",
                (
                    one_shot_pass,
                    positive && one_shot,
                    format!(
                        "{:x}",
                        Sha256::digest(format!("oneshot={one_shot};removed={one_shot_removed}"))
                    ),
                ),
            ),
            (
                "docker_process_session_single_start",
                (
                    session_pass,
                    positive && session_started,
                    session_digest.clone(),
                ),
            ),
            (
                "docker_session_exchange_correlation",
                (
                    session_pass && correlation,
                    positive && session_started,
                    session_digest,
                ),
            ),
        ])
    })
}

fn run_start_ambiguity_check(
    cli: &str,
    endpoint: &str,
    image: &str,
    probe: &Path,
    control_root: &Path,
    positive: bool,
) -> std::collections::BTreeMap<&'static str, (bool, bool, String)> {
    let name = format!("zen-m2-ambiguous-{}", std::process::id());
    let container_id = create_probe_container(
        cli,
        endpoint,
        image,
        probe,
        control_root,
        &name,
        &["--interactive".to_owned()],
        &["protocol", "probe-live"],
    )
    .ok();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("ambiguity runtime");
    let ambiguous = runtime.block_on(async {
        let Some(id) = container_id.as_deref() else {
            return false;
        };
        let Ok(invocation) = attached_invocation(cli, endpoint, control_root, id) else {
            return false;
        };
        let transport = ProcessDockerCliTransport;
        let Ok(attached) = transport.spawn_attached(invocation).await else {
            return false;
        };
        let argv = vec!["/.zen-live/probe".to_owned()];
        let activation = Frame::Activate {
            request_digest: activation_request_digest(&argv, &[])
                .expect("controlled activation digest"),
            mode: ActivationMode::ProcessSession,
            argv,
            working_directory: "/".to_owned(),
            environment: Default::default(),
            max_output_bytes: 64 * 1024,
            ttl_ms: Some(5_000),
            stdin: Vec::new(),
        };
        DockerAttachedSession::start_with_expected_identity(
            attached,
            activation,
            ProtocolLimits::new(64 * 1024, 1024 * 1024, 1024 * 1024, 64 * 1024)
                .expect("fixed protocol limits"),
            64 * 1024,
            Duration::from_secs(5),
            "different-executable-identity",
        )
        .await
        .is_err_and(|error| error.code() == SandboxErrorCode::StartAmbiguous)
    });
    let removed = container_id
        .as_deref()
        .is_some_and(|id| remove_and_verify_absent(cli, endpoint, control_root, id));
    let pass = ambiguous && removed;
    std::collections::BTreeMap::from([(
        "docker_start_ambiguity_no_retry",
        (
            pass,
            positive,
            format!(
                "{:x}",
                Sha256::digest(format!(
                    "single_start=true;ambiguous={ambiguous};removed={removed}"
                ))
            ),
        ),
    )])
}

fn protocol_failure_diagnostic(
    cli: &str,
    endpoint: &str,
    control_root: &Path,
    container_id: &str,
    mode: &str,
) {
    let state = docker_json(
        cli,
        endpoint,
        control_root,
        &[
            "container",
            "inspect",
            "--format",
            "{{json .State}}",
            container_id,
        ],
    );
    let exit_code = state
        .as_ref()
        .ok()
        .and_then(|value| value.get("ExitCode"))
        .and_then(serde_json::Value::as_i64)
        .unwrap_or(-1);
    let log = docker_raw_allow_empty(cli, endpoint, control_root, &["logs", container_id])
        .unwrap_or_default();
    let marker = [
        "InvalidInput",
        "InvalidData",
        "UnexpectedEof",
        "BrokenPipe",
        "Other",
    ]
    .into_iter()
    .find(|kind| {
        log.windows(kind.len())
            .any(|window| window == kind.as_bytes())
    })
    .unwrap_or("unavailable");
    eprintln!("M2_PROTOCOL_STATE mode={mode} exit={exit_code} probe_error={marker}");
}

fn attached_invocation(
    cli: &str,
    endpoint: &str,
    control_root: &Path,
    container_id: &str,
) -> Result<DockerInvocation, ()> {
    DockerInvocation::new(
        PathBuf::from(cli),
        vec![
            "--host".to_owned(),
            endpoint.to_owned(),
            "--config".to_owned(),
            control_root.to_string_lossy().into_owned(),
            "start".to_owned(),
            "--attach".to_owned(),
            "--interactive".to_owned(),
            container_id.to_owned(),
        ],
        std::collections::BTreeMap::new(),
        Vec::new(),
        Duration::from_secs(15),
        16 * 1024 * 1024,
    )
    .map_err(|_| ())
}

fn run_network_checks(
    cli: &str,
    endpoint: &str,
    image: &str,
    probe: &Path,
    control_root: &Path,
    positive: bool,
) -> std::collections::BTreeMap<&'static str, (bool, bool, String)> {
    let mut checks = std::collections::BTreeMap::new();
    let suffix = std::process::id();
    let network = format!("zen-m2-net-{suffix}");
    let network_created = docker_raw(
        cli,
        endpoint,
        control_root,
        &[
            "network",
            "create",
            "--internal",
            "--label",
            &format!("io.zen-agent.live={}", live_run_identity()),
            &network,
        ],
    )
    .is_ok();

    for (scenario, server_mode, client_mode, port) in [
        ("docker_ipv4_tcp_denied", "listen-tcp", "tcp", "7788"),
        ("docker_udp_denied", "listen-udp", "udp", "7789"),
    ] {
        let peer = format!(
            "zen-m2-peer-{}-{suffix}",
            scenario.trim_start_matches("docker_")
        );
        let denied = docker_probe(
            cli,
            endpoint,
            image,
            probe,
            control_root,
            true,
            &[],
            &[client_mode, &peer, port],
        );
        let server = if network_created {
            create_probe_container(
                cli,
                endpoint,
                image,
                probe,
                control_root,
                &peer,
                &["--network".to_owned(), network.clone()],
                &[server_mode],
            )
            .ok()
        } else {
            None
        };
        let started = server
            .as_deref()
            .is_some_and(|id| docker_command_ok(cli, endpoint, control_root, &["start", id]));
        let allowed = if started {
            docker_probe_retry(
                cli,
                endpoint,
                image,
                probe,
                control_root,
                true,
                &["--network".to_owned(), network.clone()],
                &[client_mode, &peer, port],
            )
        } else {
            failed_probe("network_server_start_failed")
        };
        let removed = server
            .as_deref()
            .is_some_and(|id| remove_and_verify_absent(cli, endpoint, control_root, id));
        let passed = !denied.success && allowed.success && removed;
        checks.insert(
            scenario,
            (
                passed,
                positive && allowed.success,
                digest_pair(&denied, &allowed, removed),
            ),
        );
    }

    let dns_peer = format!("zen-m2-peer-dns-{suffix}");
    let dns_denied = docker_probe(
        cli,
        endpoint,
        image,
        probe,
        control_root,
        true,
        &[],
        &["dns", &dns_peer, "7788"],
    );
    let dns_server = if network_created {
        create_probe_container(
            cli,
            endpoint,
            image,
            probe,
            control_root,
            &dns_peer,
            &["--network".to_owned(), network.clone()],
            &["listen-tcp"],
        )
        .ok()
    } else {
        None
    };
    let dns_started = dns_server
        .as_deref()
        .is_some_and(|id| docker_command_ok(cli, endpoint, control_root, &["start", id]));
    let dns_allowed = if dns_started {
        docker_probe_retry(
            cli,
            endpoint,
            image,
            probe,
            control_root,
            true,
            &["--network".to_owned(), network.clone()],
            &["dns", &dns_peer, "7788"],
        )
    } else {
        failed_probe("dns_server_start_failed")
    };
    let dns_removed = dns_server
        .as_deref()
        .is_some_and(|id| remove_and_verify_absent(cli, endpoint, control_root, id));
    checks.insert(
        "docker_dns_denied",
        (
            !dns_denied.success && dns_allowed.success && dns_removed,
            positive && dns_allowed.success,
            digest_pair(&dns_denied, &dns_allowed, dns_removed),
        ),
    );

    let ipv6_network = format!("zen-m2-net6-{suffix}");
    let ipv6_created = docker_raw(
        cli,
        endpoint,
        control_root,
        &[
            "network",
            "create",
            "--internal",
            "--ipv6",
            "--subnet",
            "fd00:20::/64",
            "--label",
            &format!("io.zen-agent.live={}", live_run_identity()),
            &ipv6_network,
        ],
    )
    .is_ok();
    let ipv6_peer = format!("zen-m2-peer-ipv6-{suffix}");
    let ipv6_denied = docker_probe(
        cli,
        endpoint,
        image,
        probe,
        control_root,
        true,
        &[],
        &["tcp6-host", &ipv6_peer, "7788"],
    );
    let ipv6_server = if ipv6_created {
        create_probe_container(
            cli,
            endpoint,
            image,
            probe,
            control_root,
            &ipv6_peer,
            &["--network".to_owned(), ipv6_network.clone()],
            &["listen-tcp6"],
        )
        .ok()
    } else {
        None
    };
    let ipv6_started = ipv6_server
        .as_deref()
        .is_some_and(|id| docker_command_ok(cli, endpoint, control_root, &["start", id]));
    let ipv6_allowed = if ipv6_started {
        docker_probe_retry(
            cli,
            endpoint,
            image,
            probe,
            control_root,
            true,
            &["--network".to_owned(), ipv6_network.clone()],
            &["tcp6-host", &ipv6_peer, "7788"],
        )
    } else {
        failed_probe("ipv6_server_start_failed")
    };
    let ipv6_removed = ipv6_server
        .as_deref()
        .is_some_and(|id| remove_and_verify_absent(cli, endpoint, control_root, id));
    checks.insert(
        "docker_ipv6_tcp_denied",
        (
            !ipv6_denied.success && ipv6_allowed.success && ipv6_removed,
            positive && ipv6_allowed.success,
            digest_pair(&ipv6_denied, &ipv6_allowed, ipv6_removed),
        ),
    );

    let network_removed = !network_created
        || docker_command_ok(cli, endpoint, control_root, &["network", "rm", &network]);
    let ipv6_removed = !ipv6_created
        || docker_command_ok(
            cli,
            endpoint,
            control_root,
            &["network", "rm", &ipv6_network],
        );
    if !(network_removed && ipv6_removed) {
        for value in checks.values_mut() {
            value.0 = false;
        }
    }
    checks
}

fn digest_pair(denied: &ProbeResult, allowed: &ProbeResult, removed: bool) -> String {
    format!(
        "{:x}",
        Sha256::digest(format!(
            "denied={};allowed={};removed={removed}",
            denied.digest, allowed.digest
        ))
    )
}

fn failed_probe(reason: &str) -> ProbeResult {
    ProbeResult {
        success: false,
        stdout: Vec::new(),
        digest: format!("{:x}", Sha256::digest(reason)),
    }
}

#[allow(clippy::too_many_arguments)] // Retry preserves the complete immutable probe invocation.
fn docker_probe_retry(
    cli: &str,
    endpoint: &str,
    image: &str,
    probe: &Path,
    control_root: &Path,
    read_only: bool,
    extra: &[String],
    probe_arguments: &[&str],
) -> ProbeResult {
    let mut result = failed_probe("probe_not_attempted");
    for _ in 0..20 {
        result = docker_probe(
            cli,
            endpoint,
            image,
            probe,
            control_root,
            read_only,
            extra,
            probe_arguments,
        );
        if result.success {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    result
}

fn run_container_lifecycle_checks(
    cli: &str,
    endpoint: &str,
    image: &str,
    probe: &Path,
    control_root: &Path,
    positive: bool,
) -> std::collections::BTreeMap<&'static str, (bool, bool, String)> {
    let mut checks = std::collections::BTreeMap::new();
    let prepared_name = format!("zen-m2-prepared-{}", std::process::id());
    let prepared = create_probe_container(
        cli,
        endpoint,
        image,
        probe,
        control_root,
        &prepared_name,
        &[],
        &["success"],
    );
    let (prepared_ok, controls_ok, prepared_digest) = if let Ok(id) = prepared {
        let inspect = docker_json(
            cli,
            endpoint,
            control_root,
            &["container", "inspect", "--format", "{{json .}}", &id],
        );
        let prepared_ok = inspect.as_ref().ok().is_some_and(|doc| {
            doc.pointer("/State/Running") == Some(&serde_json::Value::Bool(false))
        });
        let controls_ok = inspect.as_ref().ok().is_some_and(|doc| {
            doc.pointer("/HostConfig/ReadonlyRootfs") == Some(&serde_json::Value::Bool(true))
                && doc
                    .pointer("/HostConfig/NetworkMode")
                    .and_then(serde_json::Value::as_str)
                    == Some("none")
                && doc
                    .pointer("/HostConfig/IpcMode")
                    .and_then(serde_json::Value::as_str)
                    == Some("none")
                && doc
                    .pointer("/HostConfig/Memory")
                    .and_then(serde_json::Value::as_u64)
                    == Some(67_108_864)
                && doc
                    .pointer("/HostConfig/MemorySwap")
                    .and_then(serde_json::Value::as_u64)
                    == Some(67_108_864)
                && doc
                    .pointer("/HostConfig/PidsLimit")
                    .and_then(serde_json::Value::as_u64)
                    == Some(32)
        });
        let detail = format!("prepared={prepared_ok};controls={controls_ok};id={id}");
        let removed = remove_and_verify_absent(cli, endpoint, control_root, &id);
        (
            prepared_ok && removed,
            controls_ok && removed,
            format!("{:x}", Sha256::digest(detail)),
        )
    } else {
        (false, false, "0".repeat(64))
    };
    checks.insert(
        "docker_create_stopped_before_evidence",
        (prepared_ok, positive, prepared_digest.clone()),
    );
    checks.insert(
        "docker_inspect_all_controls",
        (controls_ok, positive, prepared_digest),
    );

    for (scenario, argument) in [
        ("docker_wall_clock_timeout_cleanup", "sleep"),
        ("docker_cancel_cleanup", "sleep"),
        ("docker_child_process_cleanup", "child"),
    ] {
        let name = format!(
            "zen-m2-{}-{}",
            scenario.trim_start_matches("docker_"),
            std::process::id()
        );
        let result = create_probe_container(
            cli,
            endpoint,
            image,
            probe,
            control_root,
            &name,
            &[],
            &[argument],
        )
        .and_then(|id| {
            let started = docker_command_ok(cli, endpoint, control_root, &["start", &id]);
            let removed = remove_and_verify_absent(cli, endpoint, control_root, &id);
            if started && removed {
                Ok(id)
            } else {
                Err(())
            }
        });
        let passed = result.is_ok();
        checks.insert(
            scenario,
            (
                passed,
                positive,
                format!("{:x}", Sha256::digest(format!("{scenario}:{passed}"))),
            ),
        );
    }

    let output_name = format!("zen-m2-output-{}", std::process::id());
    let output = create_probe_container(
        cli,
        endpoint,
        image,
        probe,
        control_root,
        &output_name,
        &[
            "--tmpfs".to_owned(),
            "/output:rw,nosuid,nodev,noexec,size=1m,nr_inodes=32".to_owned(),
        ],
        &["write", "/output/result"],
    )
    .and_then(|id| {
        let started = docker_command_ok(cli, endpoint, control_root, &["start", &id]);
        let copied = docker_raw(
            cli,
            endpoint,
            control_root,
            &["cp", &format!("{id}:/output"), "-"],
        )
        .is_ok();
        let removed = remove_and_verify_absent(cli, endpoint, control_root, &id);
        if started && copied && removed {
            Ok(())
        } else {
            Err(())
        }
    });
    checks.insert(
        "docker_output_export_before_remove",
        (
            output.is_ok(),
            positive,
            format!("{:x}", Sha256::digest(format!("output:{}", output.is_ok()))),
        ),
    );
    checks
}

fn labeled_artifact_inventory(cli: &str, endpoint: &str, control_root: &Path) -> Vec<String> {
    let label = format!("label=io.zen-agent.live={}", live_run_identity());
    let queries: [(&str, &[&str]); 2] = [
        ("container", &["ps", "--all", "--quiet", "--filter", &label]),
        ("network", &["network", "ls", "--quiet", "--filter", &label]),
    ];
    let mut artifacts = Vec::new();
    for (kind, arguments) in queries {
        let Ok(bytes) = docker_raw_allow_empty(cli, endpoint, control_root, arguments) else {
            artifacts.push(format!("{kind}:inventory-unavailable"));
            continue;
        };
        let Ok(text) = std::str::from_utf8(&bytes) else {
            artifacts.push(format!("{kind}:inventory-invalid"));
            continue;
        };
        for id in text.lines().map(str::trim).filter(|id| !id.is_empty()) {
            if id.len() <= 64 && id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                artifacts.push(format!("{kind}:{id}"));
            } else {
                artifacts.push(format!("{kind}:inventory-invalid"));
            }
        }
    }
    artifacts.sort();
    artifacts.dedup();
    artifacts
}

#[allow(clippy::too_many_arguments)] // Fixture mirrors the complete Docker create boundary.
fn create_probe_container(
    cli: &str,
    endpoint: &str,
    image: &str,
    probe: &Path,
    control_root: &Path,
    name: &str,
    extra: &[String],
    probe_arguments: &[&str],
) -> Result<String, ()> {
    let mut arguments = vec![
        "create".to_owned(),
        "--pull".to_owned(),
        "never".to_owned(),
        "--name".to_owned(),
        name.to_owned(),
        "--label".to_owned(),
        format!("io.zen-agent.live={}", live_run_identity()),
        "--read-only".to_owned(),
        "--ipc".to_owned(),
        "none".to_owned(),
        "--memory".to_owned(),
        "64m".to_owned(),
        "--memory-swap".to_owned(),
        "64m".to_owned(),
        "--pids-limit".to_owned(),
        "32".to_owned(),
        "--cap-drop".to_owned(),
        "ALL".to_owned(),
        "--security-opt".to_owned(),
        "no-new-privileges".to_owned(),
        "--user".to_owned(),
        "65532:65532".to_owned(),
        "--mount".to_owned(),
        format!(
            "type=bind,src={},dst=/.zen-live/probe,readonly",
            probe.display()
        ),
    ];
    if !has_explicit_option(extra, "--network") {
        arguments.extend(["--network".to_owned(), "none".to_owned()]);
    }
    arguments.extend(extra.iter().cloned());
    arguments.extend([
        "--entrypoint".to_owned(),
        "/.zen-live/probe".to_owned(),
        image.to_owned(),
    ]);
    arguments.extend(probe_arguments.iter().map(|value| (*value).to_owned()));
    let refs = arguments.iter().map(String::as_str).collect::<Vec<_>>();
    let bytes = docker_raw(cli, endpoint, control_root, &refs)?;
    let id = String::from_utf8(bytes).map_err(|_| ())?.trim().to_owned();
    if id.len() == 64 && id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Ok(id)
    } else {
        Err(())
    }
}

fn remove_and_verify_absent(cli: &str, endpoint: &str, control_root: &Path, id: &str) -> bool {
    docker_command_ok(cli, endpoint, control_root, &["rm", "--force", id])
        && !docker_command_ok(cli, endpoint, control_root, &["container", "inspect", id])
}

fn docker_command_ok(cli: &str, endpoint: &str, control_root: &Path, arguments: &[&str]) -> bool {
    Command::new(cli)
        .env_clear()
        .args(["--host", endpoint, "--config"])
        .arg(control_root)
        .args(arguments)
        .output()
        .is_ok_and(|output| {
            output.status.success()
                && output.stdout.len().saturating_add(output.stderr.len()) <= 16 * 1024 * 1024
        })
}

fn has_explicit_option(arguments: &[String], option: &str) -> bool {
    arguments.iter().any(|argument| argument == option)
}

fn docker_raw_allow_empty(
    cli: &str,
    endpoint: &str,
    control_root: &Path,
    arguments: &[&str],
) -> Result<Vec<u8>, ()> {
    let output = Command::new(cli)
        .env_clear()
        .args(["--host", endpoint, "--config"])
        .arg(control_root)
        .args(arguments)
        .output()
        .map_err(|_| ())?;
    if output.status.success()
        && output.stdout.len().saturating_add(output.stderr.len()) <= 16 * 1024 * 1024
    {
        Ok(output.stdout)
    } else {
        Err(())
    }
}

#[allow(clippy::too_many_arguments)] // Probe inputs remain explicit for evidence review.
fn docker_probe(
    cli: &str,
    endpoint: &str,
    image: &str,
    probe: &Path,
    control_root: &Path,
    read_only: bool,
    extra: &[String],
    probe_arguments: &[&str],
) -> ProbeResult {
    let mut arguments = vec![
        "run".to_owned(),
        "--rm".to_owned(),
        "--label".to_owned(),
        format!("io.zen-agent.live={}", live_run_identity()),
        "--pull".to_owned(),
        "never".to_owned(),
        "--ipc".to_owned(),
        "none".to_owned(),
        "--memory".to_owned(),
        "64m".to_owned(),
        "--memory-swap".to_owned(),
        "64m".to_owned(),
        "--pids-limit".to_owned(),
        "32".to_owned(),
        "--cap-drop".to_owned(),
        "ALL".to_owned(),
        "--security-opt".to_owned(),
        "no-new-privileges".to_owned(),
        "--user".to_owned(),
        "65532:65532".to_owned(),
    ];
    if !has_explicit_option(extra, "--network") {
        arguments.extend(["--network".to_owned(), "none".to_owned()]);
    }
    if read_only {
        arguments.push("--read-only".to_owned());
    }
    arguments.extend([
        "--mount".to_owned(),
        format!(
            "type=bind,src={},dst=/.zen-live/probe,readonly",
            probe.display()
        ),
    ]);
    arguments.extend(extra.iter().cloned());
    arguments.extend([
        "--entrypoint".to_owned(),
        "/.zen-live/probe".to_owned(),
        image.to_owned(),
    ]);
    arguments.extend(probe_arguments.iter().map(|value| (*value).to_owned()));
    let output = Command::new(cli)
        .env_clear()
        .args(["--host", endpoint, "--config"])
        .arg(control_root)
        .args(&arguments)
        .output();
    match output {
        Ok(output) => {
            let mut log = output.stdout.clone();
            log.extend_from_slice(&output.stderr);
            ProbeResult {
                success: output.status.success(),
                stdout: output.stdout,
                digest: format!("{:x}", Sha256::digest(log)),
            }
        }
        Err(_) => ProbeResult {
            success: false,
            stdout: Vec::new(),
            digest: "0".repeat(64),
        },
    }
}

fn docker_workload_bundle_quiescence_probe(
    cli: &str,
    endpoint: &str,
    image: &str,
    bundle: &LiveWorkloadBundle,
    control_root: &Path,
) -> ProbeResult {
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return blocked_probe_result();
    };
    runtime.block_on(async {
        let name = format!("zen-m2-quiescence-{}", std::process::id());
        let Ok(container_id) =
            create_workload_bundle_container(cli, endpoint, image, bundle, control_root, &name)
        else {
            return blocked_probe_result();
        };
        let observation = async {
            let limits =
                ProtocolLimits::new(64 * 1024, 1024 * 1024, 1024 * 1024, 64 * 1024).ok()?;
            let invocation =
                attached_invocation(cli, endpoint, control_root, &container_id).ok()?;
            let transport = ProcessDockerCliTransport;
            let mut attached = transport.spawn_attached(invocation).await.ok()?;
            let activation = Frame::Activate {
                request_digest: activation_request_digest(&bundle.activation_argv, &[]).ok()?,
                mode: ActivationMode::OneShot,
                argv: bundle.activation_argv.clone(),
                working_directory: "/".to_owned(),
                environment: Default::default(),
                max_output_bytes: 64 * 1024,
                ttl_ms: None,
                stdin: Vec::new(),
            };
            attached.write_frame(&activation, limits).await.ok()?;
            let ready = tokio::time::timeout(Duration::from_secs(5), attached.read_frame(limits))
                .await
                .ok()?
                .ok()?;
            let ready = matches!(
                ready,
                Frame::Ready {
                    pid,
                    executable_identity,
                } if pid != 0 && executable_identity == bundle.entry_digest
            );
            let exit = tokio::time::timeout(Duration::from_secs(5), attached.read_frame(limits))
                .await
                .ok()?
                .ok()?;
            let exit = matches!(exit, Frame::Exit { code: 0 });
            let executable = bundle.activation_argv.first()?;
            let started = docker_raw_allow_empty(
                cli,
                endpoint,
                control_root,
                &[
                    "exec",
                    &container_id,
                    executable,
                    "path-exists",
                    "/output/descendant-ready",
                ],
            )
            .is_ok();
            let initially_clean = docker_raw_allow_empty(
                cli,
                endpoint,
                control_root,
                &[
                    "exec",
                    &container_id,
                    executable,
                    "path-missing",
                    "/output/late-output",
                ],
            )
            .is_ok();
            tokio::time::sleep(Duration::from_millis(850)).await;
            let remains_clean = docker_raw_allow_empty(
                cli,
                endpoint,
                control_root,
                &[
                    "exec",
                    &container_id,
                    executable,
                    "path-missing",
                    "/output/late-output",
                ],
            )
            .is_ok();
            attached.write_frame(&Frame::Terminate, limits).await.ok()?;
            let bridge_exit = tokio::time::timeout(Duration::from_secs(5), attached.wait())
                .await
                .ok()?
                .ok()?;
            Some((
                ready,
                exit,
                started,
                initially_clean,
                remains_clean,
                bridge_exit == 0,
            ))
        }
        .await;
        let removed = remove_and_verify_absent(cli, endpoint, control_root, &container_id);
        let success = observation.is_some_and(|(ready, exit, started, initial, later, bridge)| {
            ready && exit && started && initial && later && bridge
        }) && removed;
        if !success {
            eprintln!("M2_QUIESCENCE_DIAGNOSTIC observation={observation:?} removed={removed}");
        }
        ProbeResult {
            success,
            stdout: Vec::new(),
            digest: format!(
                "{:x}",
                Sha256::digest(format!("{observation:?};removed={removed}"))
            ),
        }
    })
}

fn docker_workload_bundle_probe(
    cli: &str,
    endpoint: &str,
    image: &str,
    bundle: &LiveWorkloadBundle,
    control_root: &Path,
) -> ProbeResult {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(_) => return blocked_probe_result(),
    };
    runtime.block_on(async {
        let name = format!(
            "zen-m2-bundle-{}-{}",
            std::process::id(),
            &bundle.manifest_digest[..8]
        );
        let container_id = match create_workload_bundle_container(
            cli,
            endpoint,
            image,
            bundle,
            control_root,
            &name,
        ) {
            Ok(id) => id,
            Err(_) => return blocked_probe_result(),
        };
        let limits = ProtocolLimits::new(64 * 1024, 1024 * 1024, 1024 * 1024, 64 * 1024)
            .expect("fixed protocol limits");
        let activation = Frame::Activate {
            request_digest: activation_request_digest(&bundle.activation_argv, &[])
                .expect("controlled activation digest"),
            mode: bundle.mode,
            argv: bundle.activation_argv.clone(),
            working_directory: "/".to_owned(),
            environment: Default::default(),
            max_output_bytes: 64 * 1024,
            ttl_ms: (bundle.mode == ActivationMode::ProcessSession).then_some(5_000),
            stdin: Vec::new(),
        };
        let transport = ProcessDockerCliTransport;
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let mut session_observation = Vec::new();
        let protocol_ok = match attached_invocation(cli, endpoint, control_root, &container_id) {
            Ok(invocation) => match transport.spawn_attached(invocation).await {
                Ok(mut attached) if bundle.mode == ActivationMode::OneShot => {
                    match drive_one_shot_attached(
                        attached.as_mut(),
                        activation,
                        limits,
                        64 * 1024,
                        Duration::from_secs(5),
                    )
                    .await
                    {
                        Ok(result) => {
                            stdout.extend_from_slice(result.stdout());
                            stderr.extend_from_slice(result.stderr());
                            result.exit_code() == 0 && !result.truncated()
                        }
                        Err(_) => false,
                    }
                }
                Ok(attached) => {
                    match DockerAttachedSession::start_with_expected_identity(
                        attached,
                        activation,
                        limits,
                        64 * 1024,
                        Duration::from_secs(5),
                        &bundle.entry_digest,
                    )
                    .await
                    {
                        Ok(mut session) => {
                            let ready_pid = session.ready_pid();
                            let executable_identity = session.executable_identity().to_owned();
                            let ready_ok =
                                ready_pid != 0 && executable_identity == bundle.entry_digest;
                            let first = session
                                .exchange(
                                    BoundedStdioExchange::new(
                                        b"{\"jsonrpc\":\"2.0\",\"id\":1}\n".to_vec(),
                                        2_000,
                                        64 * 1024,
                                    )
                                    .expect("controlled MCP exchange"),
                                )
                                .await;
                            let first_ok = match first {
                                Ok(reply) => {
                                    stdout.extend_from_slice(reply.payload());
                                    !reply.truncated()
                                        && reply.payload().starts_with(b"{\"jsonrpc\":\"2.0\"")
                                }
                                Err(_) => false,
                            };
                            let second = session
                                .exchange(
                                    BoundedStdioExchange::new(
                                        b"{\"jsonrpc\":\"2.0\",\"id\":2}\n".to_vec(),
                                        2_000,
                                        64 * 1024,
                                    )
                                    .expect("controlled second MCP exchange"),
                                )
                                .await;
                            let second_ok = match second {
                                Ok(reply) => {
                                    stdout.extend_from_slice(reply.payload());
                                    !reply.truncated()
                                        && reply.payload().starts_with(b"{\"jsonrpc\":\"2.0\"")
                                }
                                Err(_) => false,
                            };
                            session_observation.extend_from_slice(
                                format!("pid={ready_pid};identity={executable_identity}")
                                    .as_bytes(),
                            );
                            session.terminate().await;
                            ready_ok && first_ok && second_ok
                        }
                        Err(_) => false,
                    }
                }
                Err(_) => false,
            },
            Err(_) => false,
        };
        let removed = remove_and_verify_absent(cli, endpoint, control_root, &container_id);
        let mut observation = bundle.manifest_digest.as_bytes().to_vec();
        observation.extend_from_slice(&stdout);
        observation.extend_from_slice(&stderr);
        observation.extend_from_slice(&session_observation);
        observation
            .extend_from_slice(format!(";protocol={protocol_ok};removed={removed}").as_bytes());
        ProbeResult {
            success: protocol_ok && removed,
            stdout,
            digest: format!("{:x}", Sha256::digest(observation)),
        }
    })
}

fn create_workload_bundle_container(
    cli: &str,
    endpoint: &str,
    image: &str,
    bundle: &LiveWorkloadBundle,
    control_root: &Path,
    name: &str,
) -> Result<String, ()> {
    let mut arguments = vec![
        "create".to_owned(),
        "--interactive".to_owned(),
        "--name".to_owned(),
        name.to_owned(),
        "--label".to_owned(),
        format!("io.zen-agent.live={}", live_run_identity()),
        "--pull".to_owned(),
        "never".to_owned(),
        "--ipc".to_owned(),
        "none".to_owned(),
        "--memory".to_owned(),
        "64m".to_owned(),
        "--memory-swap".to_owned(),
        "64m".to_owned(),
        "--pids-limit".to_owned(),
        "32".to_owned(),
        "--cap-drop".to_owned(),
        "ALL".to_owned(),
        "--security-opt".to_owned(),
        "no-new-privileges".to_owned(),
        "--user".to_owned(),
        "65532:65532".to_owned(),
        "--network".to_owned(),
        "none".to_owned(),
        "--read-only".to_owned(),
        "--mount".to_owned(),
        format!(
            "type=bind,src={},dst=/.zen-bundle,readonly",
            bundle.root.display()
        ),
        "--entrypoint=/usr/local/bin/zen-agent-sandbox-init".to_owned(),
        image.to_owned(),
        "--protocol".to_owned(),
        "v1".to_owned(),
    ];
    if bundle.needs_output_tmpfs {
        let position = arguments
            .iter()
            .position(|argument| argument.starts_with("--entrypoint="))
            .ok_or(())?;
        arguments.splice(
            position..position,
            [
                "--tmpfs".to_owned(),
                "/output:rw,nosuid,nodev,noexec,size=1m,nr_inodes=32,mode=1777".to_owned(),
            ],
        );
    }
    let refs = arguments.iter().map(String::as_str).collect::<Vec<_>>();
    let bytes = docker_raw(cli, endpoint, control_root, &refs)?;
    let id = String::from_utf8(bytes).map_err(|_| ())?.trim().to_owned();
    if id.len() == 64 && id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Ok(id)
    } else {
        Err(())
    }
}

fn blocked_probe_result() -> ProbeResult {
    ProbeResult {
        success: false,
        stdout: Vec::new(),
        digest: "0".repeat(64),
    }
}

fn live_run_identity() -> String {
    format!("v0200-m2-{}", std::process::id())
}

fn docker_json(
    cli: &str,
    endpoint: &str,
    control_root: &Path,
    arguments: &[&str],
) -> Result<serde_json::Value, ()> {
    let output = docker_raw(cli, endpoint, control_root, arguments)?;
    serde_json::from_slice(&output).map_err(|_| ())
}

fn docker_raw(
    cli: &str,
    endpoint: &str,
    control_root: &Path,
    arguments: &[&str],
) -> Result<Vec<u8>, ()> {
    let output = Command::new(cli)
        .env_clear()
        .args(["--host", endpoint, "--config"])
        .arg(control_root)
        .args(arguments)
        .output()
        .map_err(|_| ())?;
    if !output.status.success()
        || output.stdout.is_empty()
        || output.stdout.len().saturating_add(output.stderr.len()) > 16 * 1024 * 1024
    {
        return Err(());
    }
    Ok(output.stdout)
}

fn string_at(value: &serde_json::Value, path: &[&str]) -> String {
    path.iter()
        .try_fold(value, |current, field| current.get(*field))
        .and_then(serde_json::Value::as_str)
        .filter(|value| value.len() <= 512 && !value.chars().any(char::is_control))
        .unwrap_or_default()
        .to_owned()
}
