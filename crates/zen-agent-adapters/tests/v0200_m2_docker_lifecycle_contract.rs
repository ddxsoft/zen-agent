use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use zen_agent_adapters::{
    build_docker_invocation, build_docker_start_invocation, drive_one_shot_attached,
    inspect_docker_service_root_policy, parse_docker_discovery_ids,
    parse_docker_reconcile_observation, reconcile_docker_artifact, reconcile_docker_startup,
    terminate_attached_docker_session, DockerArtifactState, DockerAttachedProcess,
    DockerAttachedSession, DockerLocalBreaker, DockerOneShotProtocol, DockerOperation,
    DockerProcessSessionProtocol, DockerReconcileObservation, DockerRecoveryControl,
    DockerSnapshotStore, DockerTransportError,
};
use zen_agent_core::{
    DockerContainerIdentityProfileConfig, DockerControlProfileConfig, DockerDaemonProfile,
    DockerImageIdentityProfileConfig, DockerInodeLimitProfileConfig, DockerPullPolicyProfile,
    DockerSandboxProfileConfig, NetworkProfile, WorkspaceMountProfile,
};
use zen_agent_domain::{
    BackendGeneration, BackendHealth, BoundedStdioExchange, CapabilitySet, ExecutionIdentity,
    ReconcileOutcome, ReconcileRequest, ResourceBinding, ResourceIdentity, SandboxAttestation,
    SandboxErrorCode, SandboxRuntimeError, SandboxStartupReconcileRequest, StartupClaimDisposition,
    StartupRecoveryEntry,
};
use zen_agent_sandbox_protocol::{ActivationMode, Frame, ProtocolLimits};

fn profile(cli: &std::path::Path, metadata: &std::path::Path) -> DockerSandboxProfileConfig {
    DockerSandboxProfileConfig {
        enabled: true,
        image: format!("agentos/runner@sha256:{}", "a".repeat(64)),
        pull_policy: DockerPullPolicyProfile::Never,
        daemon: DockerDaemonProfile::LocalOnly,
        workspace_mount: WorkspaceMountProfile::Policy,
        read_only_rootfs: true,
        network: NetworkProfile::None,
        memory_mb: 512,
        cpu_millis: 1000,
        pids_limit: 32,
        tmpfs_mb: 64,
        writable_layer_mb: 64,
        scratch_mb: 8,
        output_mb: 4,
        timeout_seconds: 120,
        max_input_bytes: 1_048_576,
        max_output_bytes: 65_536,
        cap_drop_all: true,
        no_new_privileges: true,
        run_as_non_root: true,
        control: DockerControlProfileConfig {
            cli_path: cli.to_string_lossy().into_owned(),
            cli_trust_root: cli.parent().unwrap().to_string_lossy().into_owned(),
            allowed_cli_owners: BTreeSet::from(["operator-owner".to_owned()]),
            allowed_cli_write_principals: BTreeSet::from(["operator-owner".to_owned()]),
            allowed_cli_versions: BTreeSet::from(["27.3.1".to_owned()]),
            cli_sha256: None,
            endpoint: "unix:///var/run/docker.sock".to_owned(),
            allowed_endpoint_owners: BTreeSet::from(["0:0:0660".to_owned()]),
            windows_pipe_servers: Vec::new(),
            control_timeout_seconds: 15,
        },
        image_identity: DockerImageIdentityProfileConfig {
            platform: "linux/amd64".to_owned(),
            index_digest: None,
            manifest_digest: format!("sha256:{}", "a".repeat(64)),
            config_digest: format!("sha256:{}", "c".repeat(64)),
            metadata_path: metadata.to_string_lossy().into_owned(),
            metadata_sha256: "d".repeat(64),
        },
        container_identity: DockerContainerIdentityProfileConfig {
            uid: 65532,
            gid: 65532,
        },
        inode_limits: DockerInodeLimitProfileConfig {
            tmpfs: 4096,
            scratch: 2048,
            output: 1024,
        },
        snapshot_max_entries: 10_000,
    }
}

fn reconcile_request(container_id: &str) -> ReconcileRequest {
    reconcile_request_for(container_id, "00000000-0000-4000-8000-000000000001")
}

fn reconcile_request_for(container_id: &str, execution_id: &str) -> ReconcileRequest {
    serde_json::from_value(serde_json::json!({
        "schema_revision": 1,
        "execution_id": execution_id,
        "lease_id": "00000000-0000-4000-8000-000000000002",
        "backend": "docker",
        "backend_generation": 7,
        "nonce": "0123456789abcdef0123456789abcdef",
        "owner_token": "fedcba9876543210fedcba9876543210",
        "artifact_identity": format!("docker-container:v1:{container_id}")
    }))
    .unwrap()
}

fn create_owned_root(
    snapshots: &DockerSnapshotStore,
    execution_id: &ExecutionIdentity,
    service_instance: &str,
) {
    use sha2::{Digest, Sha256};

    let source = tempfile::tempdir().unwrap();
    std::fs::write(source.path().join("input"), b"x").unwrap();
    let digest =
        zen_agent_domain::SecurityDigest::parse(format!("sha256:{:x}", Sha256::digest(b"x")))
            .unwrap();
    let binding = ResourceBinding::new(
        source
            .path()
            .join("input")
            .to_string_lossy()
            .replace('\\', "/"),
        ResourceIdentity::snapshot(digest).unwrap(),
    )
    .unwrap();
    snapshots
        .seal_owned(
            execution_id,
            source.path(),
            &[zen_agent_adapters::DockerSnapshotRequest::new(binding, 1, 1).unwrap()],
            1,
            service_instance,
            BackendGeneration::new(7).unwrap(),
        )
        .unwrap();
}

fn recovery_labels(request: &ReconcileRequest, service: &str) -> BTreeMap<String, String> {
    use sha2::{Digest, Sha256};
    let digest = |value: &str| format!("sha256:{:x}", Sha256::digest(value.as_bytes()));
    BTreeMap::from([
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
            digest(request.owner_token().as_str()),
        ),
        (
            "io.zen-agent.nonce".to_owned(),
            digest(request.nonce().as_str()),
        ),
        (
            "io.zen-agent.generation".to_owned(),
            request.backend_generation().value().to_string(),
        ),
        ("io.zen-agent.service".to_owned(), service.to_owned()),
    ])
}

struct RecoveryControl {
    observation: Mutex<Result<Option<DockerReconcileObservation>, SandboxRuntimeError>>,
    events: Mutex<Vec<String>>,
    remove_fails: bool,
    absent: bool,
}

struct StartupControl {
    discoveries: Mutex<VecDeque<Result<Vec<String>, SandboxRuntimeError>>>,
    observations: BTreeMap<String, DockerReconcileObservation>,
    removed: Mutex<BTreeSet<String>>,
    fail_remove: Option<String>,
    fail_verify: Option<String>,
}

#[async_trait]
impl DockerRecoveryControl for StartupControl {
    async fn observe(
        &self,
        container_id: &str,
    ) -> Result<Option<DockerReconcileObservation>, SandboxRuntimeError> {
        Ok(self.observations.get(container_id).cloned())
    }

    async fn remove(&self, container_id: &str) -> Result<(), SandboxRuntimeError> {
        if self.fail_remove.as_deref() == Some(container_id) {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::ReconcileFailed,
            ));
        }
        self.removed.lock().unwrap().insert(container_id.to_owned());
        Ok(())
    }

    async fn verify_absent(&self, container_id: &str) -> Result<bool, SandboxRuntimeError> {
        if self.fail_verify.as_deref() == Some(container_id) {
            return Ok(false);
        }
        Ok(self.removed.lock().unwrap().contains(container_id))
    }

    async fn discover(&self, _service: &str) -> Result<Vec<String>, SandboxRuntimeError> {
        self.discoveries
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| Ok(Vec::new()))
    }

    async fn cleanup_local_artifacts(
        &self,
        _request: &ReconcileRequest,
    ) -> Result<(), SandboxRuntimeError> {
        unreachable!()
    }
}

struct SessionCleanupControl {
    events: Mutex<Vec<String>>,
    absent: AtomicBool,
    remove_fails: bool,
}

#[async_trait]
impl DockerRecoveryControl for SessionCleanupControl {
    async fn observe(
        &self,
        _container_id: &str,
    ) -> Result<Option<DockerReconcileObservation>, SandboxRuntimeError> {
        unreachable!()
    }

    async fn remove(&self, _container_id: &str) -> Result<(), SandboxRuntimeError> {
        self.events.lock().unwrap().push("rm".to_owned());
        if self.remove_fails {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::TerminationFailed,
            ));
        }
        self.absent.store(true, Ordering::SeqCst);
        Ok(())
    }

    async fn verify_absent(&self, _container_id: &str) -> Result<bool, SandboxRuntimeError> {
        self.events.lock().unwrap().push("verify-absent".to_owned());
        Ok(self.absent.load(Ordering::SeqCst))
    }

    async fn discover(&self, _service: &str) -> Result<Vec<String>, SandboxRuntimeError> {
        unreachable!()
    }

    async fn cleanup_local_artifacts(
        &self,
        _request: &ReconcileRequest,
    ) -> Result<(), SandboxRuntimeError> {
        unreachable!()
    }
}

#[async_trait]
impl DockerRecoveryControl for RecoveryControl {
    async fn observe(
        &self,
        _container_id: &str,
    ) -> Result<Option<DockerReconcileObservation>, SandboxRuntimeError> {
        self.events.lock().unwrap().push("inspect".to_owned());
        self.observation.lock().unwrap().clone()
    }

    async fn remove(&self, _container_id: &str) -> Result<(), SandboxRuntimeError> {
        self.events.lock().unwrap().push("rm".to_owned());
        if self.remove_fails {
            Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::ReconcileFailed,
            ))
        } else {
            Ok(())
        }
    }

    async fn verify_absent(&self, _container_id: &str) -> Result<bool, SandboxRuntimeError> {
        self.events.lock().unwrap().push("verify-absent".to_owned());
        Ok(self.absent)
    }

    async fn discover(&self, _service: &str) -> Result<Vec<String>, SandboxRuntimeError> {
        Ok(Vec::new())
    }

    async fn cleanup_local_artifacts(
        &self,
        _request: &ReconcileRequest,
    ) -> Result<(), SandboxRuntimeError> {
        self.events.lock().unwrap().push("cleanup-local".to_owned());
        Ok(())
    }
}

#[tokio::test]
async fn startup_reconcile_empty_inventory_returns_a_complete_empty_report() {
    let service = tempfile::tempdir().unwrap();
    #[cfg(windows)]
    protect_fixture_dacl(service.path());
    let snapshots = DockerSnapshotStore::new(
        inspect_docker_service_root_policy(service.path()).unwrap(),
        16,
    )
    .unwrap();
    let control = RecoveryControl {
        observation: Mutex::new(Ok(None)),
        events: Mutex::new(Vec::new()),
        remove_fails: false,
        absent: true,
    };
    let request = SandboxStartupReconcileRequest::new(Vec::new()).unwrap();

    let result = reconcile_docker_startup(
        &request,
        BackendGeneration::new(7).unwrap(),
        "service-a",
        &control,
        &snapshots,
    )
    .await
    .unwrap();

    assert!(result.report().claim_outcomes().is_empty());
    assert_eq!(result.report().discovered_container_count(), 0);
    assert_eq!(result.report().discovered_filesystem_count(), 0);
    assert!(result.discovered_container_ids().is_empty());
    assert!(result.discovered_filesystem_execution_ids().is_empty());
}

#[tokio::test]
async fn startup_reconcile_partitions_claimed_and_unclaimed_container_and_filesystem_artifacts() {
    let service = tempfile::tempdir().unwrap();
    #[cfg(windows)]
    protect_fixture_dacl(service.path());
    let snapshots = DockerSnapshotStore::new(
        inspect_docker_service_root_policy(service.path()).unwrap(),
        16,
    )
    .unwrap();
    let claimed_id = "c".repeat(64);
    let unclaimed_id = "d".repeat(64);
    let claim = reconcile_request_for(&claimed_id, "00000000-0000-4000-8000-000000000011");
    let unclaimed = reconcile_request_for(&unclaimed_id, "00000000-0000-4000-8000-000000000012");
    create_owned_root(&snapshots, claim.execution_id(), "service-a");
    create_owned_root(&snapshots, unclaimed.execution_id(), "service-a");
    let control = StartupControl {
        discoveries: Mutex::new(
            vec![
                Ok(vec![claimed_id.clone(), unclaimed_id.clone()]),
                Ok(vec![unclaimed_id.clone()]),
                Ok(Vec::new()),
            ]
            .into(),
        ),
        observations: BTreeMap::from([
            (
                claimed_id.clone(),
                DockerReconcileObservation::new(
                    claimed_id.clone(),
                    DockerArtifactState::Running,
                    recovery_labels(&claim, "service-a"),
                )
                .unwrap(),
            ),
            (
                unclaimed_id.clone(),
                DockerReconcileObservation::new(
                    unclaimed_id.clone(),
                    DockerArtifactState::Prepared,
                    recovery_labels(&unclaimed, "service-a"),
                )
                .unwrap(),
            ),
        ]),
        removed: Mutex::new(BTreeSet::new()),
        fail_remove: None,
        fail_verify: None,
    };
    let page = SandboxStartupReconcileRequest::new(vec![StartupRecoveryEntry::claimed(claim)])
        .unwrap()
        .claims_only();
    let page_result = reconcile_docker_startup(
        &page,
        BackendGeneration::new(7).unwrap(),
        "service-a",
        &control,
        &snapshots,
    )
    .await
    .unwrap();
    assert_eq!(page_result.report().disposed_unclaimed_container_count(), 0);
    assert_eq!(page_result.report().disposed_unclaimed_filesystem_count(), 0);
    assert_eq!(page_result.report().claim_outcomes()[0].disposition(), StartupClaimDisposition::Terminated);
    assert_eq!(*control.removed.lock().unwrap(), BTreeSet::from([claimed_id]));
    assert_eq!(
        snapshots.discover_owned_execution_roots("service-a", BackendGeneration::new(7).unwrap()).unwrap(),
        BTreeSet::from([unclaimed.execution_id().clone()])
    );

    let request = SandboxStartupReconcileRequest::new(vec![StartupRecoveryEntry::intent(
        unclaimed.execution_id().clone(),
    )])
    .unwrap();
    let result = reconcile_docker_startup(
        &request,
        BackendGeneration::new(7).unwrap(),
        "service-a",
        &control,
        &snapshots,
    )
    .await
    .unwrap();

    assert_eq!(result.report().discovered_container_count(), 1);
    assert_eq!(result.report().discovered_filesystem_count(), 1);
    assert_eq!(result.report().disposed_unclaimed_container_count(), 1);
    assert_eq!(result.report().disposed_unclaimed_filesystem_count(), 1);
    assert!(result.report().claim_outcomes().is_empty());
    assert_eq!(
        result.disposed_unclaimed_container_ids(),
        &BTreeSet::from([unclaimed_id])
    );
    assert!(snapshots
        .discover_owned_execution_roots("service-a", BackendGeneration::new(7).unwrap())
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn startup_reconcile_rejects_duplicate_identity_mismatch_and_cleanup_uncertainty() {
    let service = tempfile::tempdir().unwrap();
    #[cfg(windows)]
    protect_fixture_dacl(service.path());
    let snapshots = DockerSnapshotStore::new(
        inspect_docker_service_root_policy(service.path()).unwrap(),
        16,
    )
    .unwrap();
    let container_id = "e".repeat(64);
    let claim = reconcile_request_for(&container_id, "00000000-0000-4000-8000-000000000021");
    let request =
        SandboxStartupReconcileRequest::new(vec![StartupRecoveryEntry::claimed(claim.clone())])
            .unwrap();

    for control in [
        StartupControl {
            discoveries: Mutex::new(
                vec![Ok(vec![container_id.clone(), container_id.clone()])].into(),
            ),
            observations: BTreeMap::new(),
            removed: Mutex::new(BTreeSet::new()),
            fail_remove: None,
            fail_verify: None,
        },
        StartupControl {
            discoveries: Mutex::new(vec![Ok(vec![container_id.clone()])].into()),
            observations: BTreeMap::from([(
                container_id.clone(),
                DockerReconcileObservation::new(
                    container_id.clone(),
                    DockerArtifactState::Running,
                    recovery_labels(&claim, "other-service"),
                )
                .unwrap(),
            )]),
            removed: Mutex::new(BTreeSet::new()),
            fail_remove: None,
            fail_verify: None,
        },
        StartupControl {
            discoveries: Mutex::new(vec![Ok(vec![container_id.clone()])].into()),
            observations: BTreeMap::from([(
                container_id.clone(),
                DockerReconcileObservation::new(
                    container_id.clone(),
                    DockerArtifactState::Running,
                    recovery_labels(&claim, "service-a"),
                )
                .unwrap(),
            )]),
            removed: Mutex::new(BTreeSet::new()),
            fail_remove: Some(container_id.clone()),
            fail_verify: None,
        },
        StartupControl {
            discoveries: Mutex::new(vec![Ok(vec![container_id.clone()])].into()),
            observations: BTreeMap::from([(
                container_id.clone(),
                DockerReconcileObservation::new(
                    container_id.clone(),
                    DockerArtifactState::Running,
                    recovery_labels(&claim, "service-a"),
                )
                .unwrap(),
            )]),
            removed: Mutex::new(BTreeSet::new()),
            fail_remove: None,
            fail_verify: Some(container_id.clone()),
        },
    ] {
        let error = reconcile_docker_startup(
            &request,
            BackendGeneration::new(7).unwrap(),
            "service-a",
            &control,
            &snapshots,
        )
        .await
        .unwrap_err();
        assert_eq!(error.code(), SandboxErrorCode::ReconcileFailed);
    }
}

#[cfg(windows)]
fn protect_fixture_dacl(root: &std::path::Path) {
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

#[tokio::test]
async fn reconcile_maps_owned_stopped_running_exited_and_missing_artifacts() {
    let id = &"e".repeat(64);
    let request = reconcile_request(id);
    let labels = recovery_labels(&request, "service-a");
    for (state, expected, expected_events) in [
        (
            DockerArtifactState::Prepared,
            ReconcileOutcome::Prepared,
            vec!["inspect"],
        ),
        (
            DockerArtifactState::Running,
            ReconcileOutcome::Running,
            vec!["inspect"],
        ),
        (
            DockerArtifactState::Exited,
            ReconcileOutcome::Terminated,
            vec!["inspect", "rm", "verify-absent", "cleanup-local"],
        ),
    ] {
        let control = RecoveryControl {
            observation: Mutex::new(Ok(Some(
                DockerReconcileObservation::new(id.to_owned(), state, labels.clone()).unwrap(),
            ))),
            events: Mutex::new(Vec::new()),
            remove_fails: false,
            absent: true,
        };
        assert_eq!(
            reconcile_docker_artifact(
                &request,
                BackendGeneration::new(7).unwrap(),
                "service-a",
                &control,
            )
            .await
            .unwrap(),
            expected
        );
        assert_eq!(*control.events.lock().unwrap(), expected_events);
    }

    let missing = RecoveryControl {
        observation: Mutex::new(Ok(None)),
        events: Mutex::new(Vec::new()),
        remove_fails: false,
        absent: true,
    };
    assert_eq!(
        reconcile_docker_artifact(
            &request,
            BackendGeneration::new(7).unwrap(),
            "service-a",
            &missing,
        )
        .await
        .unwrap(),
        ReconcileOutcome::NotFound
    );
    assert_eq!(
        *missing.events.lock().unwrap(),
        ["inspect", "cleanup-local"]
    );
}

#[tokio::test]
async fn reconcile_never_deletes_identity_mismatches_and_maps_uncertainty() {
    let id = &"e".repeat(64);
    let request = reconcile_request(id);
    let baseline = recovery_labels(&request, "service-a");
    for field in [
        "io.zen-agent.service",
        "io.zen-agent.owner",
        "io.zen-agent.execution",
        "io.zen-agent.lease",
        "io.zen-agent.generation",
        "io.zen-agent.nonce",
        "io.zen-agent.schema",
    ] {
        let mut labels = baseline.clone();
        labels.insert(field.to_owned(), "wrong".to_owned());
        let control = RecoveryControl {
            observation: Mutex::new(Ok(Some(
                DockerReconcileObservation::new(id.to_owned(), DockerArtifactState::Exited, labels)
                    .unwrap(),
            ))),
            events: Mutex::new(Vec::new()),
            remove_fails: false,
            absent: true,
        };
        assert_eq!(
            reconcile_docker_artifact(
                &request,
                BackendGeneration::new(7).unwrap(),
                "service-a",
                &control,
            )
            .await
            .unwrap(),
            ReconcileOutcome::IdentityMismatch,
            "{field}"
        );
        assert_eq!(*control.events.lock().unwrap(), ["inspect"]);
    }

    let reused = RecoveryControl {
        observation: Mutex::new(Ok(Some(
            DockerReconcileObservation::new("f".repeat(64), DockerArtifactState::Exited, baseline)
                .unwrap(),
        ))),
        events: Mutex::new(Vec::new()),
        remove_fails: false,
        absent: true,
    };
    assert_eq!(
        reconcile_docker_artifact(
            &request,
            BackendGeneration::new(7).unwrap(),
            "service-a",
            &reused,
        )
        .await
        .unwrap(),
        ReconcileOutcome::IdentityMismatch
    );

    for control in [
        RecoveryControl {
            observation: Mutex::new(Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::BackendUnavailable,
            ))),
            events: Mutex::new(Vec::new()),
            remove_fails: false,
            absent: true,
        },
        RecoveryControl {
            observation: Mutex::new(Ok(Some(
                DockerReconcileObservation::new(
                    id.to_owned(),
                    DockerArtifactState::Exited,
                    recovery_labels(&request, "service-a"),
                )
                .unwrap(),
            ))),
            events: Mutex::new(Vec::new()),
            remove_fails: true,
            absent: false,
        },
    ] {
        assert_eq!(
            reconcile_docker_artifact(
                &request,
                BackendGeneration::new(7).unwrap(),
                "service-a",
                &control,
            )
            .await
            .unwrap_err()
            .code(),
            SandboxErrorCode::ReconcileFailed
        );
    }

    let stale_generation = RecoveryControl {
        observation: Mutex::new(Ok(None)),
        events: Mutex::new(Vec::new()),
        remove_fails: false,
        absent: true,
    };
    assert_eq!(
        reconcile_docker_artifact(
            &request,
            BackendGeneration::new(8).unwrap(),
            "service-a",
            &stale_generation,
        )
        .await
        .unwrap(),
        ReconcileOutcome::IdentityMismatch
    );
    assert!(stale_generation.events.lock().unwrap().is_empty());
}

#[test]
fn local_breaker_starts_unavailable_and_requires_complete_disposition() {
    let breaker = DockerLocalBreaker::new();
    let claimed = "a".repeat(64);
    let missing = "b".repeat(64);
    let orphan = "c".repeat(64);
    assert!(matches!(breaker.health(), BackendHealth::Unavailable(_)));
    let attestation = SandboxAttestation::new(
        zen_agent_domain::BackendKind::Docker,
        "docker-27.3.1".to_owned(),
        CapabilitySet::new([]),
        None,
        BackendGeneration::new(7).unwrap(),
        Vec::new(),
    )
    .unwrap();
    assert!(breaker
        .complete_startup(
            attestation.clone(),
            BTreeSet::from([claimed.clone()]),
            BTreeSet::from([claimed.clone(), orphan.clone()]),
            BTreeSet::new(),
        )
        .is_err());
    assert!(!breaker.is_ready());
    breaker
        .complete_startup(
            attestation.clone(),
            BTreeSet::from([claimed.clone(), missing]),
            BTreeSet::from([claimed, orphan.clone()]),
            BTreeSet::from([orphan]),
        )
        .unwrap();
    assert_eq!(breaker.health(), BackendHealth::Ready(attestation.clone()));
    breaker.open("cleanup uncertain");
    assert!(!breaker.is_ready());
    assert!(breaker
        .complete_startup(
            attestation.clone(),
            BTreeSet::from(["short".to_owned()]),
            BTreeSet::new(),
            BTreeSet::new(),
        )
        .is_err());

    let claimed_fs = ExecutionIdentity::new();
    let orphan_fs = ExecutionIdentity::new();
    assert!(breaker
        .complete_startup_with_filesystem(
            attestation.clone(),
            BTreeSet::new(),
            BTreeSet::new(),
            BTreeSet::new(),
            BTreeSet::from([claimed_fs.clone()]),
            BTreeSet::from([claimed_fs.clone(), orphan_fs.clone()]),
            BTreeSet::new(),
        )
        .is_err());
    breaker
        .complete_startup_with_filesystem(
            attestation.clone(),
            BTreeSet::new(),
            BTreeSet::new(),
            BTreeSet::new(),
            BTreeSet::from([claimed_fs.clone()]),
            BTreeSet::from([claimed_fs, orphan_fs.clone()]),
            BTreeSet::from([orphan_fs]),
        )
        .unwrap();
}

#[test]
fn reconcile_parser_is_bounded_and_distinguishes_container_states() {
    let id = "e".repeat(64);
    let request = reconcile_request(&id);
    let labels = recovery_labels(&request, "service-a");
    for (status, running, expected) in [
        ("created", false, DockerArtifactState::Prepared),
        ("running", true, DockerArtifactState::Running),
        ("exited", false, DockerArtifactState::Exited),
    ] {
        let bytes = serde_json::to_vec(&serde_json::json!({
            "Id": id,
            "State": {"Status": status, "Running": running},
            "Config": {"Labels": labels},
        }))
        .unwrap();
        assert_eq!(
            parse_docker_reconcile_observation(&bytes).unwrap().state(),
            expected
        );
    }
    assert!(parse_docker_reconcile_observation(&vec![b'x'; 1024 * 1024 + 1]).is_err());
    assert!(parse_docker_reconcile_observation(br#"{"Id":"bad"}"#).is_err());
}

#[test]
fn discovery_parser_accepts_only_bounded_unique_full_container_ids() {
    let a = "a".repeat(64);
    let b = "b".repeat(64);
    assert_eq!(
        parse_docker_discovery_ids(format!("{a}\n{b}\n").as_bytes()).unwrap(),
        vec![a.clone(), b]
    );
    assert!(parse_docker_discovery_ids(format!("{a}\n{a}\n").as_bytes()).is_err());
    assert!(parse_docker_discovery_ids(b"short\n").is_err());
    let oversized = (0..=4096)
        .map(|index| format!("{index:064x}\n"))
        .collect::<String>();
    assert!(parse_docker_discovery_ids(oversized.as_bytes()).is_err());
}

#[test]
fn orphan_discovery_invocation_uses_only_exact_schema_and_service_labels() {
    let root = tempfile::tempdir().unwrap();
    let invocation = build_docker_invocation(
        &profile(
            &std::env::current_exe().unwrap(),
            &root.path().join("identity.json"),
        ),
        &root.path().join("docker-config"),
        DockerOperation::DiscoverOwned("service-a".to_owned()),
    )
    .unwrap();
    assert_eq!(
        &invocation.argv()[4..],
        [
            "ps",
            "--all",
            "--no-trunc",
            "--filter",
            "label=io.zen-agent.schema=v0.20.0-m2",
            "--filter",
            "label=io.zen-agent.service=service-a",
            "--format",
            "{{.ID}}",
        ]
    );
    assert!(!invocation.argv().iter().any(|arg| arg.contains("name=")));
}

#[test]
fn attached_start_invocation_is_exact_and_has_no_retry_or_shell_surface() {
    let root = tempfile::tempdir().unwrap();
    let profile = profile(
        &std::env::current_exe().unwrap(),
        &root.path().join("identity.json"),
    );
    let id = "e".repeat(64);
    let invocation =
        build_docker_start_invocation(&profile, &root.path().join("docker-config"), &id).unwrap();

    assert_eq!(
        invocation.argv(),
        [
            "--host",
            "unix:///var/run/docker.sock",
            "--config",
            root.path().join("docker-config").to_string_lossy().as_ref(),
            "start",
            "--attach",
            "--interactive",
            id.as_str(),
        ]
    );
    assert!(invocation.stdin().is_empty());
    assert!(invocation.env_clear());
    assert_eq!(
        invocation
            .argv()
            .iter()
            .filter(|arg| arg.as_str() == "start")
            .count(),
        1
    );
}

#[test]
fn one_shot_protocol_requires_one_ordered_ready_and_separates_output() {
    let mut protocol = DockerOneShotProtocol::new(16).unwrap();
    assert!(protocol
        .accept(Frame::Ready {
            pid: 42,
            executable_identity: format!("sha256:{}", "a".repeat(64)),
        })
        .unwrap()
        .is_none());
    assert!(protocol
        .accept(Frame::Stdout {
            exchange_id: None,
            payload: b"out".to_vec(),
        })
        .unwrap()
        .is_none());
    assert!(protocol
        .accept(Frame::Stderr {
            exchange_id: None,
            payload: b"err".to_vec(),
        })
        .unwrap()
        .is_none());
    let result = protocol.accept(Frame::Exit { code: 7 }).unwrap().unwrap();
    assert_eq!(result.exit_code(), 7);
    assert_eq!(result.stdout(), b"out");
    assert_eq!(result.stderr(), b"err");

    let missing_ready = DockerOneShotProtocol::new(16)
        .unwrap()
        .accept(Frame::Exit { code: 0 })
        .unwrap_err();
    assert_eq!(missing_ready.code(), SandboxErrorCode::StartAmbiguous);

    let mut duplicate_ready = DockerOneShotProtocol::new(16).unwrap();
    duplicate_ready
        .accept(Frame::Ready {
            pid: 42,
            executable_identity: "bundle-entry".to_owned(),
        })
        .unwrap();
    let error = duplicate_ready
        .accept(Frame::Ready {
            pid: 43,
            executable_identity: "other-entry".to_owned(),
        })
        .unwrap_err();
    assert_eq!(error.code(), SandboxErrorCode::StartAmbiguous);
}

#[test]
fn one_shot_protocol_rejects_aggregate_output_overflow() {
    let mut protocol = DockerOneShotProtocol::new(4).unwrap();
    protocol
        .accept(Frame::Ready {
            pid: 42,
            executable_identity: "bundle-entry".to_owned(),
        })
        .unwrap();
    let error = protocol
        .accept(Frame::Stdout {
            exchange_id: None,
            payload: b"12345".to_vec(),
        })
        .unwrap_err();
    assert_eq!(error.code(), SandboxErrorCode::OutputLimitExceeded);
}

#[test]
fn process_session_serializes_monotonic_exchanges_until_matching_reply_end() {
    let mut protocol = DockerProcessSessionProtocol::new(16).unwrap();
    protocol
        .accept_ready(Frame::Ready {
            pid: 42,
            executable_identity: "bundle-entry".to_owned(),
        })
        .unwrap();
    protocol
        .accept_reply(Frame::Stdout {
            exchange_id: None,
            payload: b"pre".to_vec(),
        })
        .unwrap();
    let request = BoundedStdioExchange::new(b"one".to_vec(), 100, 16).unwrap();
    assert_eq!(
        protocol.begin_exchange(&request).unwrap(),
        Frame::Exchange {
            exchange_id: 1,
            timeout_ms: 50,
            payload: b"one".to_vec(),
        }
    );
    assert!(protocol
        .accept_reply(Frame::Stdout {
            exchange_id: Some(1),
            payload: b"reply".to_vec(),
        })
        .unwrap()
        .is_none());
    let reply = protocol
        .accept_reply(Frame::ReplyEnd {
            exchange_id: 1,
            truncated: false,
        })
        .unwrap()
        .unwrap();
    assert_eq!(reply.payload(), b"prereply");
    assert!(!reply.truncated());

    let second = BoundedStdioExchange::new(b"two".to_vec(), 100, 16).unwrap();
    assert_eq!(
        protocol.begin_exchange(&second).unwrap(),
        Frame::Exchange {
            exchange_id: 2,
            timeout_ms: 50,
            payload: b"two".to_vec(),
        }
    );
    let replay = protocol
        .accept_reply(Frame::ReplyEnd {
            exchange_id: 1,
            truncated: false,
        })
        .unwrap_err();
    assert_eq!(replay.code(), SandboxErrorCode::LeaseStateInvalid);
}

#[test]
fn process_session_keeps_stderr_out_of_the_bounded_business_reply() {
    let mut protocol = DockerProcessSessionProtocol::new(32).unwrap();
    protocol
        .accept_ready(Frame::Ready {
            pid: 42,
            executable_identity: "bundle-entry".to_owned(),
        })
        .unwrap();
    let request = BoundedStdioExchange::new(b"request\n".to_vec(), 100, 32).unwrap();
    protocol.begin_exchange(&request).unwrap();
    protocol
        .accept_reply(Frame::Stderr {
            exchange_id: Some(1),
            payload: b"diagnostic\n".to_vec(),
        })
        .unwrap();
    protocol
        .accept_reply(Frame::Stdout {
            exchange_id: Some(1),
            payload: b"reply\n".to_vec(),
        })
        .unwrap();

    let reply = protocol
        .accept_reply(Frame::ReplyEnd {
            exchange_id: 1,
            truncated: false,
        })
        .unwrap()
        .unwrap();

    assert_eq!(reply.payload(), b"reply\n");
}

#[test]
fn process_session_reserves_transport_time_outside_the_bridge_response_window() {
    let mut protocol = DockerProcessSessionProtocol::new(16).unwrap();
    protocol
        .accept_ready(Frame::Ready {
            pid: 42,
            executable_identity: "bundle-entry".to_owned(),
        })
        .unwrap();
    let request = BoundedStdioExchange::new(b"request\n".to_vec(), 400, 16).unwrap();

    let frame = protocol.begin_exchange(&request).unwrap();

    assert_eq!(
        frame,
        Frame::Exchange {
            exchange_id: 1,
            timeout_ms: 200,
            payload: b"request\n".to_vec(),
        }
    );
}

#[test]
fn process_session_rejects_exchange_before_ready_and_reply_overflow() {
    let request = BoundedStdioExchange::new(Vec::new(), 100, 4).unwrap();
    let mut not_ready = DockerProcessSessionProtocol::new(4).unwrap();
    assert_eq!(
        not_ready.begin_exchange(&request).unwrap_err().code(),
        SandboxErrorCode::LeaseStateInvalid
    );

    let mut overflow = DockerProcessSessionProtocol::new(4).unwrap();
    overflow
        .accept_ready(Frame::Ready {
            pid: 42,
            executable_identity: "bundle-entry".to_owned(),
        })
        .unwrap();
    overflow.begin_exchange(&request).unwrap();
    assert_eq!(
        overflow
            .accept_reply(Frame::Stdout {
                exchange_id: Some(1),
                payload: b"12345".to_vec(),
            })
            .unwrap_err()
            .code(),
        SandboxErrorCode::OutputLimitExceeded
    );

    let mut unsolicited_overflow = DockerProcessSessionProtocol::new(32).unwrap();
    unsolicited_overflow
        .accept_ready(Frame::Ready {
            pid: 42,
            executable_identity: "bundle-entry".to_owned(),
        })
        .unwrap();
    unsolicited_overflow
        .accept_reply(Frame::Stderr {
            exchange_id: None,
            payload: b"diagnostic".to_vec(),
        })
        .unwrap();
    assert_eq!(
        unsolicited_overflow
            .begin_exchange(&request)
            .unwrap_err()
            .code(),
        SandboxErrorCode::OutputLimitExceeded
    );
}

struct ScriptedAttached {
    writes: Vec<Frame>,
    reads: VecDeque<Result<Frame, DockerTransportError>>,
    killed: bool,
    bridge_exit_code: i32,
}

#[async_trait]
impl DockerAttachedProcess for ScriptedAttached {
    async fn write_frame(
        &mut self,
        frame: &Frame,
        _limits: ProtocolLimits,
    ) -> Result<(), DockerTransportError> {
        self.writes.push(frame.clone());
        Ok(())
    }

    async fn read_frame(&mut self, _limits: ProtocolLimits) -> Result<Frame, DockerTransportError> {
        self.reads
            .pop_front()
            .unwrap_or(Err(DockerTransportError::ProtocolFailure))
    }

    async fn wait(&mut self) -> Result<i32, DockerTransportError> {
        Ok(self.bridge_exit_code)
    }

    async fn kill(&mut self) -> Result<(), DockerTransportError> {
        self.killed = true;
        Ok(())
    }
}

#[tokio::test]
async fn attached_one_shot_releases_terminal_barrier_before_waiting_for_bridge_exit() {
    let activation = Frame::Activate {
        request_digest: format!("sha256:{}", "1".repeat(64)),
        mode: ActivationMode::OneShot,
        argv: vec!["/.zen-bundle/tool".to_owned()],
        working_directory: "/workspace".to_owned(),
        environment: Default::default(),
        max_output_bytes: 16,
        ttl_ms: None,
        stdin: Vec::new(),
    };
    let mut attached = ScriptedAttached {
        writes: Vec::new(),
        reads: VecDeque::from([
            Ok(Frame::Ready {
                pid: 42,
                executable_identity: "bundle-entry".to_owned(),
            }),
            Ok(Frame::Stdout {
                exchange_id: None,
                payload: b"ok".to_vec(),
            }),
            Ok(Frame::Exit { code: 7 }),
        ]),
        killed: false,
        bridge_exit_code: 0,
    };
    let result = drive_one_shot_attached(
        &mut attached,
        activation.clone(),
        ProtocolLimits::new(4096, 4096, 4096, 16).unwrap(),
        16,
        Duration::from_secs(1),
    )
    .await
    .unwrap();
    assert_eq!(attached.writes, [activation, Frame::Terminate]);
    assert_eq!(result.exit_code(), 7);
    assert_eq!(result.stdout(), b"ok");
    assert!(!attached.killed);
}

#[tokio::test]
async fn attached_one_shot_stream_loss_after_activation_is_ambiguous_and_killed() {
    let activation = Frame::Activate {
        request_digest: format!("sha256:{}", "1".repeat(64)),
        mode: ActivationMode::OneShot,
        argv: vec!["/.zen-bundle/tool".to_owned()],
        working_directory: "/workspace".to_owned(),
        environment: Default::default(),
        max_output_bytes: 16,
        ttl_ms: None,
        stdin: Vec::new(),
    };
    let mut attached = ScriptedAttached {
        writes: Vec::new(),
        reads: VecDeque::from([Err(DockerTransportError::ProtocolFailure)]),
        killed: false,
        bridge_exit_code: 0,
    };
    let error = drive_one_shot_attached(
        &mut attached,
        activation,
        ProtocolLimits::new(4096, 4096, 4096, 16).unwrap(),
        16,
        Duration::from_secs(1),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code(), SandboxErrorCode::StartAmbiguous);
    assert!(attached.killed);
}

#[tokio::test]
async fn attached_one_shot_rejects_nonzero_bridge_exit_after_workload_result() {
    let mut attached = ScriptedAttached {
        writes: Vec::new(),
        reads: VecDeque::from([
            Ok(Frame::Ready {
                pid: 42,
                executable_identity: "bundle-entry".to_owned(),
            }),
            Ok(Frame::Exit { code: 0 }),
        ]),
        killed: false,
        bridge_exit_code: 9,
    };
    let error = drive_one_shot_attached(
        &mut attached,
        activation(ActivationMode::OneShot),
        ProtocolLimits::new(4096, 4096, 4096, 16).unwrap(),
        16,
        Duration::from_secs(1),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code(), SandboxErrorCode::StartAmbiguous);
    assert!(attached.killed);
}

struct SharedAttached {
    writes: Arc<Mutex<Vec<Frame>>>,
    reads: VecDeque<Result<Frame, DockerTransportError>>,
    killed: Arc<Mutex<bool>>,
}

struct HangingWriteAttached {
    writes: AtomicUsize,
    killed: Arc<AtomicBool>,
    ready: bool,
}

#[async_trait]
impl DockerAttachedProcess for HangingWriteAttached {
    async fn write_frame(
        &mut self,
        _frame: &Frame,
        _limits: ProtocolLimits,
    ) -> Result<(), DockerTransportError> {
        let index = self.writes.fetch_add(1, Ordering::SeqCst);
        if index == 0 && self.ready {
            return Ok(());
        }
        std::future::pending().await
    }

    async fn read_frame(&mut self, _limits: ProtocolLimits) -> Result<Frame, DockerTransportError> {
        if self.ready {
            self.ready = false;
            return Ok(Frame::Ready {
                pid: 42,
                executable_identity: "bundle-entry".to_owned(),
            });
        }
        std::future::pending().await
    }

    async fn wait(&mut self) -> Result<i32, DockerTransportError> {
        std::future::pending().await
    }

    async fn kill(&mut self) -> Result<(), DockerTransportError> {
        self.killed.store(true, Ordering::SeqCst);
        Ok(())
    }
}

fn activation(mode: ActivationMode) -> Frame {
    Frame::Activate {
        request_digest: format!("sha256:{}", "1".repeat(64)),
        mode,
        argv: vec!["/.zen-bundle/tool".to_owned()],
        working_directory: "/workspace".to_owned(),
        environment: Default::default(),
        max_output_bytes: 16,
        ttl_ms: (mode == ActivationMode::ProcessSession).then_some(1_000),
        stdin: Vec::new(),
    }
}

#[tokio::test]
async fn one_shot_deadline_includes_activation_write() {
    let killed = Arc::new(AtomicBool::new(false));
    let mut attached = HangingWriteAttached {
        writes: AtomicUsize::new(0),
        killed: Arc::clone(&killed),
        ready: false,
    };
    let result = tokio::time::timeout(
        Duration::from_millis(200),
        drive_one_shot_attached(
            &mut attached,
            activation(ActivationMode::OneShot),
            ProtocolLimits::new(4096, 4096, 4096, 16).unwrap(),
            16,
            Duration::from_millis(10),
        ),
    )
    .await
    .expect("one-shot ignored its own write deadline")
    .unwrap_err();
    assert_eq!(result.code(), SandboxErrorCode::StartAmbiguous);
    assert!(killed.load(Ordering::SeqCst));
}

#[tokio::test]
async fn process_session_deadlines_include_exchange_and_terminate_writes() {
    let limits = ProtocolLimits::new(4096, 4096, 4096, 16).unwrap();
    for terminate in [false, true] {
        let killed = Arc::new(AtomicBool::new(false));
        let attached = HangingWriteAttached {
            writes: AtomicUsize::new(0),
            killed: Arc::clone(&killed),
            ready: true,
        };
        let mut session = DockerAttachedSession::start(
            Box::new(attached),
            activation(ActivationMode::ProcessSession),
            limits,
            16,
            Duration::from_millis(10),
        )
        .await
        .unwrap();
        if terminate {
            tokio::time::timeout(Duration::from_millis(200), session.terminate())
                .await
                .expect("terminate ignored its write deadline");
        } else {
            let result = tokio::time::timeout(
                Duration::from_millis(200),
                session.exchange(BoundedStdioExchange::new(Vec::new(), 10, 16).unwrap()),
            )
            .await
            .expect("exchange ignored its write deadline")
            .unwrap_err();
            assert_eq!(result.code(), SandboxErrorCode::SessionExpired);
        }
        assert!(killed.load(Ordering::SeqCst));
    }
}

#[tokio::test]
async fn process_session_request_delivery_cannot_consume_the_response_reserve() {
    let limits = ProtocolLimits::new(4096, 4096, 4096, 16).unwrap();
    let killed = Arc::new(AtomicBool::new(false));
    let attached = HangingWriteAttached {
        writes: AtomicUsize::new(0),
        killed: Arc::clone(&killed),
        ready: true,
    };
    let mut session = DockerAttachedSession::start(
        Box::new(attached),
        activation(ActivationMode::ProcessSession),
        limits,
        16,
        Duration::from_secs(1),
    )
    .await
    .unwrap();

    let error = tokio::time::timeout(
        Duration::from_millis(200),
        session.exchange(BoundedStdioExchange::new(Vec::new(), 400, 16).unwrap()),
    )
    .await
    .expect("exchange request delivery consumed the bridge response reserve")
    .unwrap_err();

    assert_eq!(error.code(), SandboxErrorCode::SessionExpired);
    assert!(killed.load(Ordering::SeqCst));
}

#[async_trait]
impl DockerAttachedProcess for SharedAttached {
    async fn write_frame(
        &mut self,
        frame: &Frame,
        _limits: ProtocolLimits,
    ) -> Result<(), DockerTransportError> {
        self.writes.lock().unwrap().push(frame.clone());
        Ok(())
    }

    async fn read_frame(&mut self, _limits: ProtocolLimits) -> Result<Frame, DockerTransportError> {
        self.reads
            .pop_front()
            .unwrap_or(Err(DockerTransportError::ProtocolFailure))
    }

    async fn wait(&mut self) -> Result<i32, DockerTransportError> {
        Ok(0)
    }

    async fn kill(&mut self) -> Result<(), DockerTransportError> {
        *self.killed.lock().unwrap() = true;
        Ok(())
    }
}

#[tokio::test]
async fn process_session_termination_removes_and_verifies_the_owned_container() {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let killed = Arc::new(Mutex::new(false));
    let attached = SharedAttached {
        writes: Arc::clone(&writes),
        reads: VecDeque::from([Ok(Frame::Ready {
            pid: 42,
            executable_identity: "bundle-entry".to_owned(),
        })]),
        killed: Arc::clone(&killed),
    };
    let limits = ProtocolLimits::new(4096, 4096, 4096, 16).unwrap();
    let mut session = DockerAttachedSession::start(
        Box::new(attached),
        activation(ActivationMode::ProcessSession),
        limits,
        16,
        Duration::from_secs(1),
    )
    .await
    .unwrap();
    let cleanup = SessionCleanupControl {
        events: Mutex::new(Vec::new()),
        absent: AtomicBool::new(false),
        remove_fails: false,
    };

    terminate_attached_docker_session(&mut session, &"a".repeat(64), &cleanup)
        .await
        .unwrap();

    assert_eq!(
        *cleanup.events.lock().unwrap(),
        ["verify-absent", "rm", "verify-absent"]
    );
    assert!(matches!(
        writes.lock().unwrap().last(),
        Some(Frame::Terminate)
    ));
    assert!(*killed.lock().unwrap());
}

#[tokio::test]
async fn process_session_termination_fails_closed_without_absence_proof() {
    let attached = SharedAttached {
        writes: Arc::new(Mutex::new(Vec::new())),
        reads: VecDeque::from([Ok(Frame::Ready {
            pid: 42,
            executable_identity: "bundle-entry".to_owned(),
        })]),
        killed: Arc::new(Mutex::new(false)),
    };
    let limits = ProtocolLimits::new(4096, 4096, 4096, 16).unwrap();
    let mut session = DockerAttachedSession::start(
        Box::new(attached),
        activation(ActivationMode::ProcessSession),
        limits,
        16,
        Duration::from_secs(1),
    )
    .await
    .unwrap();
    let cleanup = SessionCleanupControl {
        events: Mutex::new(Vec::new()),
        absent: AtomicBool::new(false),
        remove_fails: true,
    };

    let error = terminate_attached_docker_session(&mut session, &"a".repeat(64), &cleanup)
        .await
        .unwrap_err();

    assert_eq!(error.code(), SandboxErrorCode::TerminationFailed);
    assert_eq!(*cleanup.events.lock().unwrap(), ["verify-absent", "rm"]);
}

#[tokio::test]
async fn attached_process_session_uses_one_start_stream_and_monotonic_exchanges() {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let killed = Arc::new(Mutex::new(false));
    let attached = SharedAttached {
        writes: Arc::clone(&writes),
        reads: VecDeque::from([
            Ok(Frame::Ready {
                pid: 42,
                executable_identity: "bundle-entry".to_owned(),
            }),
            Ok(Frame::Stdout {
                exchange_id: Some(1),
                payload: b"one".to_vec(),
            }),
            Ok(Frame::ReplyEnd {
                exchange_id: 1,
                truncated: false,
            }),
            Ok(Frame::Stdout {
                exchange_id: Some(2),
                payload: b"two".to_vec(),
            }),
            Ok(Frame::ReplyEnd {
                exchange_id: 2,
                truncated: false,
            }),
        ]),
        killed: Arc::clone(&killed),
    };
    let activation = Frame::Activate {
        request_digest: format!("sha256:{}", "1".repeat(64)),
        mode: ActivationMode::ProcessSession,
        argv: vec!["/.zen-bundle/tool".to_owned()],
        working_directory: "/workspace".to_owned(),
        environment: Default::default(),
        max_output_bytes: 16,
        ttl_ms: Some(1000),
        stdin: Vec::new(),
    };
    let limits = ProtocolLimits::new(4096, 4096, 4096, 16).unwrap();
    let mut session = DockerAttachedSession::start(
        Box::new(attached),
        activation.clone(),
        limits,
        16,
        Duration::from_secs(1),
    )
    .await
    .unwrap();
    assert_eq!(session.ready_pid(), 42);
    assert_eq!(session.executable_identity(), "bundle-entry");
    let first = session
        .exchange(BoundedStdioExchange::new(b"a".to_vec(), 100, 16).unwrap())
        .await
        .unwrap();
    let second = session
        .exchange(BoundedStdioExchange::new(b"b".to_vec(), 100, 16).unwrap())
        .await
        .unwrap();
    assert_eq!(first.payload(), b"one");
    assert_eq!(second.payload(), b"two");
    let written = writes.lock().unwrap();
    assert_eq!(written[0], activation);
    assert!(matches!(written[1], Frame::Exchange { exchange_id: 1, .. }));
    assert!(matches!(written[2], Frame::Exchange { exchange_id: 2, .. }));
    assert!(!*killed.lock().unwrap());
}

#[tokio::test]
async fn attached_process_session_stream_loss_terminates_instead_of_synthesizing_input() {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let killed = Arc::new(Mutex::new(false));
    let attached = SharedAttached {
        writes: Arc::clone(&writes),
        reads: VecDeque::from([
            Ok(Frame::Ready {
                pid: 42,
                executable_identity: "bundle-entry".to_owned(),
            }),
            Err(DockerTransportError::ProtocolFailure),
        ]),
        killed: Arc::clone(&killed),
    };
    let activation = Frame::Activate {
        request_digest: format!("sha256:{}", "1".repeat(64)),
        mode: ActivationMode::ProcessSession,
        argv: vec!["/.zen-bundle/tool".to_owned()],
        working_directory: "/workspace".to_owned(),
        environment: Default::default(),
        max_output_bytes: 16,
        ttl_ms: Some(1000),
        stdin: Vec::new(),
    };
    let mut session = DockerAttachedSession::start(
        Box::new(attached),
        activation,
        ProtocolLimits::new(4096, 4096, 4096, 16).unwrap(),
        16,
        Duration::from_secs(1),
    )
    .await
    .unwrap();
    let error = session
        .exchange(BoundedStdioExchange::new(Vec::new(), 100, 16).unwrap())
        .await
        .unwrap_err();
    assert_eq!(error.code(), SandboxErrorCode::SessionExpired);
    assert!(*killed.lock().unwrap());
    assert_eq!(writes.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn attached_process_session_rejects_mismatched_ready_executable_identity() {
    let killed = Arc::new(Mutex::new(false));
    let attached = SharedAttached {
        reads: VecDeque::from([Ok(Frame::Ready {
            pid: 7,
            executable_identity: "sha256:wrong".to_owned(),
        })]),
        writes: Arc::new(Mutex::new(Vec::new())),
        killed: Arc::clone(&killed),
    };
    let error = DockerAttachedSession::start_with_expected_identity(
        Box::new(attached),
        Frame::Activate {
            request_digest: format!("sha256:{}", "a".repeat(64)),
            mode: ActivationMode::ProcessSession,
            argv: vec!["/.zen-bundle/tool".to_owned()],
            working_directory: "/workspace".to_owned(),
            environment: Default::default(),
            max_output_bytes: 1024,
            ttl_ms: Some(1_000),
            stdin: Vec::new(),
        },
        ProtocolLimits::new(4096, 4096, 4096, 1024).unwrap(),
        1024,
        Duration::from_secs(1),
        "sha256:expected",
    )
    .await
    .err()
    .unwrap();
    assert_eq!(error.code(), SandboxErrorCode::StartAmbiguous);
    assert!(*killed.lock().unwrap());
}
