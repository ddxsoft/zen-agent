use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use zen_agent_adapters::{
    inspect_docker_service_root_policy, DockerActivationEnvironmentProvider, DockerAttachedProcess,
    DockerCliTransport, DockerCommandOutput, DockerInvocation, DockerSandboxRuntime,
    DockerServiceRootPolicy, DockerTransportError, ResolvedActivationEnvironment,
};
use zen_agent_core::{
    DockerContainerIdentityProfileConfig, DockerControlProfileConfig, DockerDaemonProfile,
    DockerImageIdentityProfileConfig, DockerInodeLimitProfileConfig, DockerPullPolicyProfile,
    DockerSandboxProfileConfig, NetworkProfile, WorkspaceMountProfile,
};
use zen_agent_domain::{BackendGeneration, EnvironmentPolicy, SandboxRuntimeError, SecurityDigest};
use zen_agent_ports::SandboxRuntimePort;
use zen_agent_sandbox_protocol::{Frame, ProtocolLimits};

fn digest(fill: char) -> SecurityDigest {
    SecurityDigest::parse(format!("sha256:{}", fill.to_string().repeat(64))).unwrap()
}

#[test]
fn docker_runtime_implements_the_m1_runtime_port_without_a_host_fallback() {
    fn assert_runtime_port<T: SandboxRuntimePort>() {}
    assert_runtime_port::<DockerSandboxRuntime<Transport, EnvironmentProvider>>();
}

fn service_policy(root: &std::path::Path) -> DockerServiceRootPolicy {
    #[cfg(windows)]
    protect_fixture_dacl(root);
    inspect_docker_service_root_policy(root).unwrap()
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
    let mut pending = vec![root.to_path_buf()];
    while let Some(path) = pending.pop() {
        let is_dir = path.is_dir();
        if is_dir {
            pending.extend(
                std::fs::read_dir(&path)
                    .unwrap()
                    .map(|entry| entry.unwrap().path()),
            );
        }
        let inheritance = if is_dir { "OICI" } else { "" };
        let sddl = format!("D:P(A;{inheritance};FA;;;{owner})")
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
        let wide_path = path
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>();
        assert_ne!(
            unsafe { SetFileSecurityW(wide_path.as_ptr(), DACL_SECURITY_INFORMATION, descriptor) },
            0
        );
        unsafe { LocalFree(descriptor.cast()) };
    }
}

fn config(metadata_path: PathBuf) -> DockerSandboxProfileConfig {
    let absolute = std::env::current_exe()
        .unwrap()
        .to_string_lossy()
        .into_owned();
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
        scratch_mb: 512,
        output_mb: 64,
        timeout_seconds: 120,
        max_input_bytes: 1_048_576,
        max_output_bytes: 65_536,
        cap_drop_all: true,
        no_new_privileges: true,
        run_as_non_root: true,
        control: DockerControlProfileConfig {
            cli_path: absolute.clone(),
            cli_trust_root: std::path::Path::new(&absolute)
                .parent()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            allowed_cli_owners: BTreeSet::from(["service-owner".to_owned()]),
            allowed_cli_write_principals: BTreeSet::from(["service-owner".to_owned()]),
            allowed_cli_versions: BTreeSet::from(["27.3.1".to_owned()]),
            cli_sha256: Some("b".repeat(64)),
            endpoint: "unix:///var/run/docker.sock".to_owned(),
            allowed_endpoint_owners: BTreeSet::from(["service-owner".to_owned()]),
            windows_pipe_servers: Vec::new(),
            control_timeout_seconds: 15,
        },
        image_identity: DockerImageIdentityProfileConfig {
            platform: "linux/amd64".to_owned(),
            index_digest: None,
            manifest_digest: format!("sha256:{}", "a".repeat(64)),
            config_digest: format!("sha256:{}", "c".repeat(64)),
            metadata_path: metadata_path.to_string_lossy().into_owned(),
            metadata_sha256: "d".repeat(64),
        },
        container_identity: DockerContainerIdentityProfileConfig {
            uid: 65532,
            gid: 65532,
        },
        inode_limits: DockerInodeLimitProfileConfig {
            tmpfs: 4096,
            scratch: 4096,
            output: 1024,
        },
        snapshot_max_entries: 10_000,
    }
}

struct Attached;
#[async_trait]
impl DockerAttachedProcess for Attached {
    async fn write_frame(
        &mut self,
        _frame: &Frame,
        _limits: ProtocolLimits,
    ) -> Result<(), DockerTransportError> {
        Err(DockerTransportError::ProtocolFailure)
    }

    async fn read_frame(&mut self, _limits: ProtocolLimits) -> Result<Frame, DockerTransportError> {
        Err(DockerTransportError::ProtocolFailure)
    }

    async fn wait(&mut self) -> Result<i32, DockerTransportError> {
        Err(DockerTransportError::ProtocolFailure)
    }

    async fn kill(&mut self) -> Result<(), DockerTransportError> {
        Ok(())
    }
}

struct Transport;
#[async_trait]
impl DockerCliTransport for Transport {
    async fn output(
        &self,
        _invocation: DockerInvocation,
    ) -> Result<DockerCommandOutput, DockerTransportError> {
        panic!("constructor must not invoke Docker")
    }

    async fn spawn_attached(
        &self,
        _invocation: DockerInvocation,
    ) -> Result<Box<dyn DockerAttachedProcess>, DockerTransportError> {
        panic!("constructor must not spawn Docker")
    }
}

struct EnvironmentProvider {
    identity: SecurityDigest,
}

struct WiderPolicyEnvironmentProvider {
    identity: SecurityDigest,
}

struct DriftingEnvironmentProvider {
    initial: SecurityDigest,
    drifted: SecurityDigest,
    drifted_now: AtomicBool,
    resolve_calls: AtomicUsize,
}

#[async_trait]
impl DockerActivationEnvironmentProvider for DriftingEnvironmentProvider {
    fn identity_digest(&self) -> &SecurityDigest {
        if self.drifted_now.load(Ordering::SeqCst) {
            &self.drifted
        } else {
            &self.initial
        }
    }

    async fn resolve(
        &self,
        policy: &EnvironmentPolicy,
        _expected_identity: &SecurityDigest,
    ) -> Result<ResolvedActivationEnvironment, SandboxRuntimeError> {
        self.resolve_calls.fetch_add(1, Ordering::SeqCst);
        ResolvedActivationEnvironment::new(policy, BTreeMap::new(), BTreeMap::new(), 1024)
    }
}

#[async_trait]
impl DockerActivationEnvironmentProvider for EnvironmentProvider {
    fn identity_digest(&self) -> &SecurityDigest {
        &self.identity
    }

    async fn resolve(
        &self,
        policy: &EnvironmentPolicy,
        expected_identity: &SecurityDigest,
    ) -> Result<ResolvedActivationEnvironment, SandboxRuntimeError> {
        assert_eq!(expected_identity, &self.identity);
        ResolvedActivationEnvironment::new(policy, BTreeMap::new(), BTreeMap::new(), 1024)
    }
}

#[async_trait]
impl DockerActivationEnvironmentProvider for WiderPolicyEnvironmentProvider {
    fn identity_digest(&self) -> &SecurityDigest {
        &self.identity
    }

    async fn resolve(
        &self,
        _policy: &EnvironmentPolicy,
        _expected_identity: &SecurityDigest,
    ) -> Result<ResolvedActivationEnvironment, SandboxRuntimeError> {
        let wider = EnvironmentPolicy::new(["EXTRA".to_owned()], []).unwrap();
        ResolvedActivationEnvironment::new(
            &wider,
            BTreeMap::from([("EXTRA".to_owned(), b"injected".to_vec())]),
            BTreeMap::new(),
            1024,
        )
    }
}

#[test]
fn docker_invocation_and_environment_are_bounded_and_redacted() {
    let _attached: Box<dyn DockerAttachedProcess> = Box::new(Attached);
    let invocation = DockerInvocation::new(
        std::env::current_exe().unwrap(),
        vec!["version".to_owned()],
        BTreeMap::new(),
        Vec::new(),
        Duration::from_secs(15),
        1024,
    )
    .unwrap();
    assert!(invocation.env_clear());
    assert_eq!(invocation.argv(), ["version"]);
    assert!(DockerInvocation::new(
        PathBuf::from("docker"),
        vec!["version".to_owned()],
        BTreeMap::new(),
        Vec::new(),
        Duration::ZERO,
        0,
    )
    .is_err());

    let policy = EnvironmentPolicy::new(["MODE".to_owned()], ["TOKEN".to_owned()]).unwrap();
    let resolved = ResolvedActivationEnvironment::new(
        &policy,
        BTreeMap::from([("MODE".to_owned(), b"test".to_vec())]),
        BTreeMap::from([("TOKEN".to_owned(), b"super-secret-value".to_vec())]),
        64,
    )
    .unwrap();
    assert!(!format!("{resolved:?}").contains("super-secret-value"));
    assert_eq!(
        resolved.protocol_environment().unwrap(),
        BTreeMap::from([
            ("MODE".to_owned(), "test".to_owned()),
            ("TOKEN".to_owned(), "super-secret-value".to_owned()),
        ])
    );
    assert!(ResolvedActivationEnvironment::new(
        &policy,
        BTreeMap::from([("EXTRA".to_owned(), Vec::new())]),
        BTreeMap::new(),
        64,
    )
    .is_err());

    let invalid_utf8 = ResolvedActivationEnvironment::new(
        &EnvironmentPolicy::new(["MODE".to_owned()], []).unwrap(),
        BTreeMap::from([("MODE".to_owned(), vec![0xff])]),
        BTreeMap::new(),
        64,
    )
    .unwrap();
    assert!(invalid_utf8.protocol_environment().is_err());
}

#[test]
fn team_template_metadata_layout_satisfies_runtime_confinement() {
    let template: serde_json::Value = serde_json::from_str(include_str!(
        "../../../packaging/team/service.team.example.json"
    ))
    .unwrap();
    let relative = template["sandbox"]["docker"]["image_identity"]["metadata_path"]
        .as_str()
        .unwrap()
        .strip_prefix("/var/lib/zen-agent/team/")
        .unwrap();
    let profile = tempfile::tempdir().unwrap();
    let root = profile.path().join("sandbox-runtime");
    std::fs::create_dir(&root).unwrap();
    let metadata = profile.path().join(relative);
    std::fs::write(&metadata, b"{}").unwrap();
    let service_root = service_policy(&root);
    let mut docker: DockerSandboxProfileConfig =
        serde_json::from_value(template["sandbox"]["docker"].clone()).unwrap();
    // Adapt only host-specific CLI paths; preserve the template's metadata layout.
    let host = config(metadata.clone());
    docker.control.cli_path = host.control.cli_path;
    docker.control.cli_trust_root = host.control.cli_trust_root;
    docker.image_identity.metadata_path = metadata.to_string_lossy().into_owned();
    DockerSandboxRuntime::new(
        docker,
        service_root,
        BackendGeneration::new(1).unwrap(),
        Arc::new(Transport),
        Arc::new(EnvironmentProvider {
            identity: digest('e'),
        }),
    )
    .expect("deployment metadata must be accepted by the production runtime constructor");
}

#[test]
fn docker_runtime_constructor_is_fail_closed_and_does_not_spawn() {
    let _collect_successful_output =
        DockerSandboxRuntime::<Transport, EnvironmentProvider>::collect_successful_output;
    let root = tempfile::tempdir().unwrap();
    let identity_path = root.path().join("image-identity.json");
    std::fs::write(&identity_path, b"{}").unwrap();
    let service_root = service_policy(root.path());
    config(identity_path.clone())
        .validate()
        .expect("fixture config must be valid before adapter authority checks");
    let runtime = DockerSandboxRuntime::new(
        config(identity_path),
        service_root,
        BackendGeneration::new(1).unwrap(),
        Arc::new(Transport),
        Arc::new(EnvironmentProvider {
            identity: digest('e'),
        }),
    )
    .unwrap();
    assert!(!runtime.health().is_ready());

    let unsafe_root = DockerServiceRootPolicy {
        root: PathBuf::from("relative"),
        service_identity: "service-owner".to_owned(),
        allowed_write_principals: BTreeSet::from(["service-owner".to_owned()]),
    };
    assert!(DockerSandboxRuntime::new(
        config(std::env::current_exe().unwrap()),
        unsafe_root,
        BackendGeneration::new(1).unwrap(),
        Arc::new(Transport),
        Arc::new(EnvironmentProvider {
            identity: digest('e')
        }),
    )
    .is_err());
}

#[tokio::test]
async fn environment_provider_identity_drift_fails_before_resolution() {
    let root = tempfile::tempdir().unwrap();
    let identity_path = root.path().join("image-identity.json");
    std::fs::write(&identity_path, b"{}").unwrap();
    let provider = Arc::new(DriftingEnvironmentProvider {
        initial: digest('e'),
        drifted: digest('f'),
        drifted_now: AtomicBool::new(false),
        resolve_calls: AtomicUsize::new(0),
    });
    let runtime = DockerSandboxRuntime::new(
        config(identity_path),
        service_policy(root.path()),
        BackendGeneration::new(1).unwrap(),
        Arc::new(Transport),
        Arc::clone(&provider),
    )
    .unwrap();
    provider.drifted_now.store(true, Ordering::SeqCst);

    let error = runtime
        .resolve_activation_environment(&EnvironmentPolicy::empty(), 1024)
        .await
        .unwrap_err();
    assert_eq!(
        error.code(),
        zen_agent_domain::SandboxErrorCode::ExecutionPlanStale
    );
    assert_eq!(provider.resolve_calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn environment_provider_result_is_revalidated_against_current_policy() {
    let root = tempfile::tempdir().unwrap();
    let identity_path = root.path().join("image-identity.json");
    std::fs::write(&identity_path, b"{}").unwrap();
    let runtime = DockerSandboxRuntime::new(
        config(identity_path),
        service_policy(root.path()),
        BackendGeneration::new(1).unwrap(),
        Arc::new(Transport),
        Arc::new(WiderPolicyEnvironmentProvider {
            identity: digest('e'),
        }),
    )
    .unwrap();

    let error = runtime
        .resolve_activation_environment(&EnvironmentPolicy::empty(), 1024)
        .await
        .unwrap_err();
    assert_eq!(
        error.code(),
        zen_agent_domain::SandboxErrorCode::ExecutionPlanStale
    );
}

#[cfg(windows)]
#[test]
fn docker_runtime_constructor_rejects_inherited_service_root_dacl() {
    let root = tempfile::tempdir().unwrap();
    let identity_path = root.path().join("image-identity.json");
    std::fs::write(&identity_path, b"{}").unwrap();
    let discovered = inspect_docker_service_root_policy(root.path()).unwrap();

    let result = DockerSandboxRuntime::new(
        config(identity_path),
        discovered,
        BackendGeneration::new(1).unwrap(),
        Arc::new(Transport),
        Arc::new(EnvironmentProvider {
            identity: digest('e'),
        }),
    );
    assert!(result.is_err());
}
