use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;
use zen_agent_adapters::{
    DockerActivationEnvironmentProvider, DockerCliTransport, DockerCommandOutput, DockerInvocation,
    DockerSandboxRuntime, DockerServiceRootPolicy, DockerSnapshotRequest, DockerSnapshotStore,
    ProcessDockerCliTransport, ResolvedActivationEnvironment,
};
use zen_agent_core::{
    DockerContainerIdentityProfileConfig, DockerControlProfileConfig, DockerDaemonProfile,
    DockerImageIdentityProfileConfig, DockerInodeLimitProfileConfig, DockerPipeServerProfileConfig,
    DockerPullPolicyProfile, DockerSandboxProfileConfig, NetworkProfile, WorkspaceMountProfile,
};
use zen_agent_domain::{
    ApprovalMode, ApprovalScope, AuditBreakerHealth, BackendGeneration, BackendHealth, BackendKind,
    BoundedStdioExchange, EnvironmentPolicy, ExecutionAuditState, ExecutionIdentity, ExecutionMode,
    ExecutionOrigin, MountAccess, MountRule, NetworkMode, PreparedResourceBinding,
    PreparedSandboxEvidence, ProcessOperationKind, ProcessPolicy, ResourceBinding,
    ResourceIdentity, ResourceLimits, RiskAssessment, RiskClass, SandboxArtifactIdentity,
    SandboxAttestation, SandboxErrorCode, SandboxExecRequest, SandboxExecutionPlan,
    SandboxExecutionPlanInput, SandboxPrepareRequest, SandboxRequestIdentity, SandboxRuntimeError,
    SecurityDigest,
};
use zen_agent_ports::{
    AdvanceExecutionOutcome, BeginExecutionIntentOutcome, BreakerMutationOutcome,
    SandboxRuntimePort,
};

use super::support::{admitted, fixture, snapshot, RecordingApprovalAuthorityStore, Script};
use crate::sandbox_execution::{
    CrashSafeExecutionCoordinator, EffectAdmissionGate, ProcessSessionDisposition,
};

const CASES: [&str; 8] = [
    "oneshot_exit_zero",
    "oneshot_nonzero",
    "process_session_lifecycle",
    "snapshot_only_intent_cleanup",
    "pre_prepared_container_cleanup",
    "prepared_restart_cleanup",
    "starting_ambiguity_cleanup",
    "terminal_audit_failure_denies_admission",
];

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

#[tokio::test]
#[ignore = "requires the explicitly provisioned M4 Docker live environment"]
pub(super) async fn docker_coordinator_live_matrix() {
    assert_eq!(
        std::env::var("ZEN_AGENT_M4_DOCKER_LIVE").as_deref(),
        Ok("1"),
        "DOCKER_GATE_PENDING: explicit opt-in missing"
    );
    let image = required("ZEN_AGENT_M4_IMAGE");
    let evidence_root = PathBuf::from(required("ZEN_AGENT_M4_EVIDENCE_ROOT"));
    let version = docker(&["version", "--format", "{{json .}}"]).await;
    assert!(
        version.exit_code == 0,
        "DOCKER_GATE_PENDING: daemon unavailable"
    );
    assert!(String::from_utf8_lossy(&version.stdout).contains("Server"));

    let mut results = Vec::new();
    for case in CASES {
        eprintln!("M4_DOCKER_LIVE case={case} phase=begin");
        let case_root = evidence_root.join(case);
        std::fs::create_dir_all(&case_root).expect("isolated live case root");
        let runtime = Arc::new(live_runtime(&image, &case_root));
        let report = zen_agent_ports::SandboxRuntimePort::reconcile_startup(
            runtime.as_ref(),
            zen_agent_domain::SandboxStartupReconcileRequest::new(Vec::new()).unwrap(),
        )
        .await
        .expect("production Docker startup reconciliation");
        assert!(report.claim_outcomes().is_empty());

        match case {
            "oneshot_exit_zero" => run_real_one_shot(&runtime, 0).await,
            "oneshot_nonzero" => run_real_one_shot(&runtime, 21).await,
            "process_session_lifecycle" => run_real_process_session(&runtime).await,
            "snapshot_only_intent_cleanup" => {
                run_real_recovery_case(&runtime, ExecutionAuditState::Intent, false, false).await
            }
            "pre_prepared_container_cleanup" => {
                run_real_recovery_case(&runtime, ExecutionAuditState::Intent, true, false).await
            }
            "prepared_restart_cleanup" => {
                run_real_recovery_case(&runtime, ExecutionAuditState::Prepared, true, false).await
            }
            "starting_ambiguity_cleanup" => {
                run_real_recovery_case(&runtime, ExecutionAuditState::Starting, true, true).await
            }
            "terminal_audit_failure_denies_admission" => {
                run_real_terminal_audit_failure(&runtime).await
            }
            _ => unreachable!(),
        }
        assert_case_residue_free(&runtime, case).await;
        let label = format!("zen-m4-live-{case}");
        let created = docker(&[
            "create",
            "--label",
            &format!("io.zen-agent.m4-positive={label}"),
            &image,
        ])
        .await;
        assert!(
            created.exit_code == 0,
            "{case}: positive control create failed"
        );
        let container = String::from_utf8(created.stdout).unwrap().trim().to_owned();
        assert_eq!(container.len(), 64, "{case}: invalid positive control id");
        let removed = docker(&["rm", "--force", &container]).await;
        assert!(
            removed.exit_code == 0,
            "{case}: positive control cleanup failed"
        );
        let absent = docker(&["inspect", &container]).await;
        assert_ne!(absent.exit_code, 0, "{case}: positive control residue");
        assert_case_residue_free(&runtime, case).await;
        results.push((case, "PASS"));
        eprintln!("M4_DOCKER_LIVE case={case} phase=pass");
    }

    assert_eq!(results.len(), 8);
    let residue = docker(&[
        "ps",
        "--all",
        "--quiet",
        "--filter",
        "label=io.zen-agent.m4-positive",
    ])
    .await;
    assert_eq!(residue.exit_code, 0);
    assert!(residue.stdout.iter().all(u8::is_ascii_whitespace));
    eprintln!("M4_DOCKER_LIVE status=PASS scenarios={results:?}");
}

type LiveDockerRuntime = DockerSandboxRuntime<ProcessDockerCliTransport, LiveEnvironmentProvider>;

fn ready_gate() -> Arc<EffectAdmissionGate> {
    let gate = Arc::new(EffectAdmissionGate::new());
    gate.mark_startup_complete_after_empty_recovery();
    gate
}

async fn run_real_one_shot(runtime: &Arc<LiveDockerRuntime>, expected_exit: i32) {
    let argument = if expected_exit == 0 {
        "success"
    } else {
        "invalid"
    };
    let flow = live_flow(runtime, ExecutionMode::OneShot, argument);
    let terminal = if expected_exit == 0 {
        flow.succeeded.clone()
    } else {
        flow.failed.clone()
    };
    let store = RecordingApprovalAuthorityStore::new(
        vec![Script::Value(admitted()), Script::Value(admitted())],
        vec![Script::Value(BeginExecutionIntentOutcome::Created(
            flow.intent.clone(),
        ))],
        vec![
            Script::Value(AdvanceExecutionOutcome::Advanced(flow.prepared.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(flow.starting.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(flow.running.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(terminal)),
        ],
        Vec::new(),
    );
    let runtime_port: Arc<dyn SandboxRuntimePort> = runtime.clone();
    let coordinator = CrashSafeExecutionCoordinator::new(store, runtime_port, ready_gate());
    let result = coordinator.execute_one_shot(flow.request).await.unwrap();
    assert_eq!(result.output.exit_code(), expected_exit);
    assert_eq!(
        result.execution.state,
        if expected_exit == 0 {
            ExecutionAuditState::Succeeded
        } else {
            ExecutionAuditState::Failed
        }
    );
}

async fn run_real_process_session(runtime: &Arc<LiveDockerRuntime>) {
    let flow = live_flow(runtime, ExecutionMode::ProcessSession, "mcp-session");
    let store = RecordingApprovalAuthorityStore::new(
        vec![
            Script::Value(admitted()),
            Script::Value(admitted()),
            Script::Value(admitted()),
            Script::Value(admitted()),
        ],
        vec![Script::Value(BeginExecutionIntentOutcome::Created(
            flow.intent.clone(),
        ))],
        vec![
            Script::Value(AdvanceExecutionOutcome::Advanced(flow.prepared.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(flow.starting.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(flow.running.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(flow.succeeded.clone())),
        ],
        Vec::new(),
    );
    let runtime_port: Arc<dyn SandboxRuntimePort> = runtime.clone();
    let coordinator = CrashSafeExecutionCoordinator::new(store, runtime_port, ready_gate());
    let mut session = coordinator
        .start_process_session(flow.request)
        .await
        .unwrap();
    let reply = coordinator
        .exchange_process_session(
            &session,
            BoundedStdioExchange::new(
                b"{\"jsonrpc\":\"2.0\",\"id\":1}\n".to_vec(),
                2_000,
                64 * 1024,
            )
            .unwrap(),
        )
        .await
        .unwrap();
    assert!(reply.payload().starts_with(b"{\"jsonrpc\":\"2.0\""));
    let second_reply = coordinator
        .exchange_process_session(
            &session,
            BoundedStdioExchange::new(
                b"{\"jsonrpc\":\"2.0\",\"id\":2}\n".to_vec(),
                2_000,
                64 * 1024,
            )
            .unwrap(),
        )
        .await
        .unwrap();
    assert!(second_reply.payload().starts_with(b"{\"jsonrpc\":\"2.0\""));
    let terminal = coordinator
        .terminate_process_session(&mut session, ProcessSessionDisposition::Succeeded)
        .await
        .unwrap();
    assert_eq!(terminal.state, ExecutionAuditState::Succeeded);
}

async fn run_real_terminal_audit_failure(runtime: &Arc<LiveDockerRuntime>) {
    let flow = live_flow(runtime, ExecutionMode::OneShot, "success");
    let gate = ready_gate();
    let store = RecordingApprovalAuthorityStore::new(
        vec![Script::Value(admitted()), Script::Value(admitted())],
        vec![Script::Value(BeginExecutionIntentOutcome::Created(
            flow.intent.clone(),
        ))],
        vec![
            Script::Value(AdvanceExecutionOutcome::Advanced(flow.prepared.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(flow.starting.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(flow.running.clone())),
            Script::Fail("terminal audit failed"),
        ],
        vec![Script::Value(BreakerMutationOutcome::Updated(snapshot(
            AuditBreakerHealth::Open,
            1,
        )))],
    );
    let runtime_port: Arc<dyn SandboxRuntimePort> = runtime.clone();
    let coordinator = CrashSafeExecutionCoordinator::new(store, runtime_port, gate.clone());
    assert!(coordinator.execute_one_shot(flow.request).await.is_err());
    assert!(!gate.effects_admitted());

    let denied_fixture = fixture(CancellationToken::new());
    assert!(coordinator
        .execute_one_shot(denied_fixture.request)
        .await
        .is_err());
}

struct LiveFlow {
    request: crate::sandbox_execution::CoordinateExecutionRequest,
    intent: zen_agent_domain::ExecutionIntentRecord,
    prepared: zen_agent_domain::ExecutionIntentRecord,
    starting: zen_agent_domain::ExecutionIntentRecord,
    running: zen_agent_domain::ExecutionIntentRecord,
    succeeded: zen_agent_domain::ExecutionIntentRecord,
    failed: zen_agent_domain::ExecutionIntentRecord,
}

fn live_flow(runtime: &LiveDockerRuntime, mode: ExecutionMode, argument: &str) -> LiveFlow {
    let base = fixture(CancellationToken::new());
    let attestation = match runtime.health() {
        BackendHealth::Ready(attestation) => attestation,
        BackendHealth::Unavailable(error) => panic!("Docker runtime not ready: {error}"),
    };
    let plan = live_plan(
        runtime.service_root().root.as_path(),
        base.request.plan.execution_id().clone(),
        &attestation,
        mode,
        argument,
    );
    let exec = SandboxExecRequest::new(
        vec!["/.zen-bundle/tool".to_owned(), argument.to_owned()],
        Vec::new(),
        64 * 1024,
    )
    .unwrap();
    let plan_digest = plan.execution_plan_digest().clone();
    let make_record = |state, revision, reason: Option<&str>| {
        let mut record = base.intent.clone();
        record.execution_plan_digest = plan_digest.clone();
        record.state = state;
        record.state_revision = revision;
        record.prepared_evidence = None;
        record.activation_attempted_at =
            (revision >= 2).then_some(time::OffsetDateTime::UNIX_EPOCH);
        record.final_reason_code = reason.map(str::to_owned);
        record
    };
    let mut request = base.request;
    request.plan = plan;
    request.exec = exec;
    LiveFlow {
        request,
        intent: make_record(ExecutionAuditState::Intent, 0, None),
        prepared: make_record(ExecutionAuditState::Prepared, 1, None),
        starting: make_record(ExecutionAuditState::Starting, 2, None),
        running: make_record(ExecutionAuditState::Running, 3, None),
        succeeded: make_record(ExecutionAuditState::Succeeded, 4, None),
        failed: make_record(
            ExecutionAuditState::Failed,
            4,
            Some("execution.nonzero_exit"),
        ),
    }
}

fn live_plan(
    service_root: &Path,
    execution_id: ExecutionIdentity,
    attestation: &SandboxAttestation,
    mode: ExecutionMode,
    argument: &str,
) -> SandboxExecutionPlan {
    let root = service_root.join(format!("workload-{execution_id}"));
    let source = root.join("src");
    std::fs::create_dir_all(&source).unwrap();
    let probe = PathBuf::from(required("ZEN_AGENT_M4_LIVE_PROBE"));
    let payload = std::fs::read(&probe).expect("live probe readable");
    let executable = source.join("tool");
    std::fs::write(&executable, &payload).unwrap();
    #[cfg(unix)]
    std::fs::set_permissions(
        &executable,
        std::fs::metadata(&probe).unwrap().permissions(),
    )
    .unwrap();
    let manifest = serde_json::json!({
        "schema_revision": "v0.20.0-workload-bundle-v1",
        "platform": "linux",
        "entry": "tool",
        "entry_sha256": format!("sha256:{}", hex_digest(&payload)),
        "interpreter": null,
        "dependencies": []
    });
    std::fs::write(
        source.join("manifest.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();

    let root_binding = snapshot_binding(&root, directory_digest(&root));
    let source_binding = snapshot_binding(&source, directory_digest(&source));
    let executable_binding = snapshot_binding(
        &executable,
        SecurityDigest::parse(format!("sha256:{}", hex_digest(&payload))).unwrap(),
    );
    let argv = vec!["/.zen-bundle/tool".to_owned(), argument.to_owned()];
    SandboxExecutionPlan::new(SandboxExecutionPlanInput {
        execution_id,
        schema_revision: 1,
        policy_revision: "m4-live-policy-v1".to_owned(),
        workspace_id: "m4-live-workspace".to_owned(),
        session_id: "m4-live-session".to_owned(),
        task_id: "m4-live-task".to_owned(),
        origin: ExecutionOrigin::LocalInteractive,
        tool_name: "m4.live.probe".to_owned(),
        tool_descriptor_digest: digest_bytes(b"m4-live-tool"),
        backend: BackendKind::Docker,
        backend_version: attestation.backend_version().to_owned(),
        backend_attestation_digest: attestation.attestation_digest().clone(),
        authorization_root: root_binding.clone(),
        working_directory: source_binding,
        executable: executable_binding,
        inputs: Vec::new(),
        request_identity: SandboxRequestIdentity::from_normalized(&argv, digest_bytes(&[]), 0)
            .unwrap(),
        mounts: vec![MountRule::new(
            root_binding,
            "/workspace",
            MountAccess::ReadOnly,
            None,
            None,
        )
        .unwrap()],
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
        .unwrap(),
        process: ProcessPolicy {
            operation: if mode == ExecutionMode::ProcessSession {
                ProcessOperationKind::McpStdioServer
            } else {
                ProcessOperationKind::OpaqueShell
            },
            mode,
            allow_children: true,
            kill_process_tree: true,
        },
        process_session_ttl_seconds: (mode == ExecutionMode::ProcessSession).then_some(60),
        normalized_action_digest: digest_bytes(b"m4-live-action"),
        risk: RiskAssessment::new([RiskClass::ProcessExecute], ["sandbox.process"]).unwrap(),
        approval_mode: ApprovalMode::ApproveOnce,
        legal_approval_scopes: [ApprovalScope::Once].into_iter().collect(),
        required_controls: attestation.supported_controls().clone(),
    })
    .unwrap()
}

async fn run_real_recovery_case(
    runtime: &Arc<LiveDockerRuntime>,
    state: ExecutionAuditState,
    create_container: bool,
    start_container: bool,
) {
    let fixture = fixture(CancellationToken::new());
    let snapshot_store = DockerSnapshotStore::new(runtime.service_root().clone(), 64).unwrap();
    let source = runtime.service_root().root.join(format!(
        "recovery-input-{}.txt",
        fixture.request.plan.execution_id()
    ));
    std::fs::write(&source, b"m4-live-recovery").unwrap();
    let binding = ResourceBinding::new(
        normalized_display_path(&source),
        ResourceIdentity::snapshot(
            SecurityDigest::parse(format!("sha256:{}", hex_digest(b"m4-live-recovery"))).unwrap(),
        )
        .unwrap(),
    )
    .unwrap();
    let request = DockerSnapshotRequest::new(binding, 1024, 1).unwrap();
    let _snapshot = snapshot_store
        .seal_owned(
            fixture.request.plan.execution_id(),
            &runtime.service_root().root,
            &[request],
            1024,
            runtime.service_instance(),
            runtime.generation(),
        )
        .unwrap();

    let container_id = if create_container {
        Some(create_owned_container(runtime, &fixture).await)
    } else {
        None
    };
    if start_container {
        let started = docker(&["start", container_id.as_deref().unwrap()]).await;
        assert_eq!(started.exit_code, 0, "recovery container start");
    }

    let mut candidate = match state {
        ExecutionAuditState::Intent => fixture.intent.clone(),
        ExecutionAuditState::Prepared => fixture.prepared.clone(),
        ExecutionAuditState::Starting => fixture.starting.clone(),
        _ => panic!("unsupported live recovery state"),
    };
    if state != ExecutionAuditState::Intent {
        let container_id = container_id.as_deref().unwrap();
        let attestation = SandboxAttestation::new(
            BackendKind::Docker,
            "docker-27.3.1".to_owned(),
            fixture.request.plan.required_controls().clone(),
            Some(SecurityDigest::parse(format!("sha256:{}", "9".repeat(64))).unwrap()),
            BackendGeneration::new(1).unwrap(),
            Vec::new(),
        )
        .unwrap();
        let evidence = PreparedSandboxEvidence::new(
            &fixture.request.plan,
            &attestation,
            SandboxPrepareRequest::new(
                fixture.lease.prepared_evidence().lease_id().clone(),
                fixture.request.lease_nonce.clone(),
                fixture.request.owner_token.clone(),
            ),
            SandboxArtifactIdentity::parse(format!("docker-container:v1:{container_id}")).unwrap(),
            Vec::new(),
            fixture
                .request
                .plan
                .approved_resource_bindings()
                .into_iter()
                .enumerate()
                .map(|(index, binding)| {
                    PreparedResourceBinding::new(binding.clone(), format!("live-{index}")).unwrap()
                })
                .collect(),
        )
        .unwrap();
        candidate.prepared_evidence = Some(evidence.persistence_record().unwrap());
    }
    let mut terminal = candidate.clone();
    terminal.state_revision += 1;
    terminal.state = if state == ExecutionAuditState::Starting {
        ExecutionAuditState::StartAmbiguous
    } else {
        ExecutionAuditState::Aborted
    };
    terminal.final_reason_code = Some(
        if state == ExecutionAuditState::Starting {
            "execution.start_ambiguous"
        } else {
            "execution.recovered_aborted"
        }
        .to_owned(),
    );

    let store = RecordingApprovalAuthorityStore::new(
        Vec::new(),
        Vec::new(),
        vec![Script::Value(AdvanceExecutionOutcome::Advanced(terminal))],
        Vec::new(),
    )
    .with_startup_recovery(
        vec![Script::Value(snapshot(AuditBreakerHealth::Closed, 0))],
        vec![Script::Value(BreakerMutationOutcome::AlreadyApplied(
            snapshot(AuditBreakerHealth::Closed, 0),
        ))],
        vec![Script::Value(vec![candidate]), Script::Value(Vec::new())],
        Vec::new(),
    );
    let gate = Arc::new(EffectAdmissionGate::new());
    let runtime_port: Arc<dyn SandboxRuntimePort> = runtime.clone();
    let coordinator = CrashSafeExecutionCoordinator::new(store, runtime_port, gate);
    let summary = coordinator.recover_startup(256).await.unwrap();
    assert_eq!(summary.recovered, 1);
    assert!(summary.startup_complete);
    assert_case_residue_free(runtime, "startup recovery").await;
}

async fn create_owned_container(
    runtime: &LiveDockerRuntime,
    fixture: &super::support::Fixture,
) -> String {
    let owner_digest = format!(
        "sha256:{}",
        hex_digest(fixture.request.owner_token.as_str().as_bytes())
    );
    let nonce_digest = format!(
        "sha256:{}",
        hex_digest(fixture.request.lease_nonce.as_str().as_bytes())
    );
    let labels = [
        ("io.zen-agent.schema", "v0.20.0-m2".to_owned()),
        (
            "io.zen-agent.execution",
            fixture.request.plan.execution_id().to_string(),
        ),
        (
            "io.zen-agent.lease",
            fixture.lease.prepared_evidence().lease_id().to_string(),
        ),
        ("io.zen-agent.owner", owner_digest),
        ("io.zen-agent.nonce", nonce_digest),
        (
            "io.zen-agent.generation",
            runtime.generation().value().to_string(),
        ),
        (
            "io.zen-agent.service",
            runtime.service_instance().to_owned(),
        ),
    ];
    let mut arguments = vec!["create".to_owned()];
    for (key, value) in labels {
        arguments.extend(["--label".to_owned(), format!("{key}={value}")]);
    }
    arguments.push(required("ZEN_AGENT_M4_IMAGE"));
    let created = docker_owned(&arguments).await;
    assert_eq!(created.exit_code, 0, "owned recovery container create");
    let container_id = String::from_utf8(created.stdout).unwrap().trim().to_owned();
    assert_eq!(container_id.len(), 64);
    container_id
}

async fn assert_case_residue_free(runtime: &LiveDockerRuntime, case: &str) {
    let containers = docker(&[
        "ps",
        "--all",
        "--quiet",
        "--filter",
        &format!("label=io.zen-agent.service={}", runtime.service_instance()),
    ])
    .await;
    assert_eq!(containers.exit_code, 0, "{case}: inventory failed");
    assert!(
        containers.stdout.iter().all(u8::is_ascii_whitespace),
        "{case}: owned container residue"
    );
    let snapshots = DockerSnapshotStore::new(runtime.service_root().clone(), 64).unwrap();
    assert!(
        snapshots
            .discover_owned_execution_roots(runtime.service_instance(), runtime.generation())
            .unwrap()
            .is_empty(),
        "{case}: owned filesystem residue"
    );
}

fn live_runtime(
    image: &str,
    evidence_root: &Path,
) -> DockerSandboxRuntime<ProcessDockerCliTransport, LiveEnvironmentProvider> {
    let cli = PathBuf::from(required("ZEN_AGENT_M4_DOCKER_CLI"));
    let identity_manifest = PathBuf::from(required("ZEN_AGENT_M4_IMAGE_IDENTITY_MANIFEST"));
    let identity_bytes = std::fs::read(&identity_manifest).expect("identity manifest readable");
    let local_identity_manifest = evidence_root.join("image-identity.json");
    std::fs::write(&local_identity_manifest, &identity_bytes).expect("stage identity manifest");
    let identity: serde_json::Value =
        serde_json::from_slice(&identity_bytes).expect("identity manifest valid");
    let string = |key: &str| {
        identity
            .get(key)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_else(|| panic!("identity manifest missing {key}"))
            .to_owned()
    };
    let pipe_server = PathBuf::from(required("ZEN_AGENT_M4_PIPE_SERVER_PATH"));
    let config = DockerSandboxProfileConfig {
        enabled: true,
        image: image.to_owned(),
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
            cli_trust_root: required("ZEN_AGENT_M4_CLI_TRUST_ROOT"),
            allowed_cli_owners: principal_set("ZEN_AGENT_M4_CLI_OWNERS"),
            allowed_cli_write_principals: principal_set("ZEN_AGENT_M4_CLI_WRITERS"),
            allowed_cli_versions: principal_set("ZEN_AGENT_M4_CLI_VERSIONS"),
            cli_sha256: Some(hex_digest(
                &std::fs::read(&cli).expect("Docker CLI readable"),
            )),
            endpoint: required("ZEN_AGENT_M4_ENDPOINT"),
            allowed_endpoint_owners: principal_set("ZEN_AGENT_M4_ENDPOINT_OWNERS"),
            windows_pipe_servers: vec![DockerPipeServerProfileConfig {
                executable_path: pipe_server.to_string_lossy().into_owned(),
                sha256: hex_digest(&std::fs::read(pipe_server).expect("pipe server readable")),
            }],
            control_timeout_seconds: 15,
        },
        image_identity: DockerImageIdentityProfileConfig {
            platform: string("platform"),
            index_digest: identity
                .get("index_digest")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned),
            manifest_digest: string("manifest_digest"),
            config_digest: string("config_digest"),
            metadata_path: local_identity_manifest.to_string_lossy().into_owned(),
            metadata_sha256: hex_digest(&identity_bytes),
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
    DockerSandboxRuntime::new(
        config,
        DockerServiceRootPolicy {
            root: evidence_root.to_path_buf(),
            service_identity: required("ZEN_AGENT_M4_SERVICE_OWNER"),
            allowed_write_principals: principal_set("ZEN_AGENT_M4_SERVICE_WRITERS"),
        },
        zen_agent_domain::BackendGeneration::new(1).unwrap(),
        Arc::new(ProcessDockerCliTransport),
        Arc::new(LiveEnvironmentProvider {
            identity: SecurityDigest::parse(format!(
                "sha256:{:x}",
                Sha256::digest(b"v0200-m4-live-environment")
            ))
            .unwrap(),
        }),
    )
    .expect("production Docker runtime construction")
}

async fn docker(arguments: &[&str]) -> DockerCommandOutput {
    docker_owned(
        &arguments
            .iter()
            .map(|value| (*value).to_owned())
            .collect::<Vec<_>>(),
    )
    .await
}

async fn docker_owned(arguments: &[String]) -> DockerCommandOutput {
    let mut argv = vec!["--host".to_owned(), required("ZEN_AGENT_M4_ENDPOINT")];
    argv.extend_from_slice(arguments);
    let invocation = DockerInvocation::new(
        PathBuf::from(required("ZEN_AGENT_M4_DOCKER_CLI")),
        argv,
        docker_environment(),
        Vec::new(),
        Duration::from_secs(15),
        1024 * 1024,
    )
    .expect("bounded Docker invocation");
    ProcessDockerCliTransport
        .output(invocation)
        .await
        .expect("Docker CLI starts")
}

fn docker_environment() -> BTreeMap<String, String> {
    let mut environment = BTreeMap::new();
    #[cfg(windows)]
    for name in ["SystemRoot", "WINDIR", "TEMP", "TMP"] {
        if let Some(value) = std::env::var_os(name) {
            environment.insert(name.to_owned(), value.to_string_lossy().into_owned());
        }
    }
    #[cfg(unix)]
    {
        environment.insert("LANG".to_owned(), "C".to_owned());
        environment.insert("LC_ALL".to_owned(), "C".to_owned());
        environment.insert("TMPDIR".to_owned(), "/tmp".to_owned());
    }
    environment
}

fn snapshot_binding(path: &Path, digest: SecurityDigest) -> ResourceBinding {
    ResourceBinding::new(
        normalized_display_path(path),
        ResourceIdentity::snapshot(digest).unwrap(),
    )
    .unwrap()
}

fn normalized_display_path(path: &Path) -> String {
    let path = path.to_string_lossy();
    path.strip_prefix(r"\\?\")
        .unwrap_or(&path)
        .replace('\\', "/")
}

#[cfg(windows)]
#[test]
fn snapshot_binding_normalizes_windows_verbatim_drive_path() {
    assert_eq!(
        normalized_display_path(Path::new(r"\\?\E:\service\workload")),
        "E:/service/workload"
    );
}

fn directory_digest(path: &Path) -> SecurityDigest {
    let mut records = directory_records(path, path);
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
    SecurityDigest::parse(format!("sha256:{:x}", hasher.finalize())).unwrap()
}

fn directory_records(root: &Path, directory: &Path) -> Vec<(u8, String, Vec<u8>)> {
    let mut records = Vec::new();
    for entry in std::fs::read_dir(directory).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        let relative = path
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .into_owned();
        if path.is_dir() {
            records.push((b'd', relative, Vec::new()));
            records.extend(directory_records(root, &path));
        } else {
            records.push((b'f', relative, std::fs::read(path).unwrap()));
        }
    }
    records
}

fn digest_bytes(bytes: &[u8]) -> SecurityDigest {
    SecurityDigest::parse(format!("sha256:{}", hex_digest(bytes))).unwrap()
}

fn required(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("DOCKER_GATE_PENDING: {name} missing"))
}

fn principal_set(name: &str) -> BTreeSet<String> {
    required(name)
        .split(';')
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .collect()
}

fn hex_digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
