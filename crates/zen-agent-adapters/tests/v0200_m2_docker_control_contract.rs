use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use async_trait::async_trait;
use sha2::{Digest, Sha256};
use zen_agent_adapters::{
    build_docker_invocation, create_verified_docker_canary, docker_adapter_supported_controls,
    docker_container_is_absent, parse_docker_canary_identity, parse_docker_create_discovery_ids,
    parse_docker_image_identity, parse_docker_info_storage_driver, parse_docker_version_identity,
    verify_cli_file_identity, DockerArtifactState, DockerCanaryControl, DockerCommandOutput,
    DockerCreateRecoveryIdentity, DockerInvocation, DockerOperation, DockerPrepareControl,
    DockerReconcileObservation, DockerTransportError,
};
use zen_agent_core::{
    DockerContainerIdentityProfileConfig, DockerControlProfileConfig, DockerDaemonProfile,
    DockerImageIdentityProfileConfig, DockerInodeLimitProfileConfig, DockerPullPolicyProfile,
    DockerSandboxProfileConfig, NetworkProfile, WorkspaceMountProfile,
};
use zen_agent_domain::{SandboxErrorCode, SandboxRuntimeError};

fn config(cli: &Path, metadata: &Path) -> DockerSandboxProfileConfig {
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
            scratch: 4096,
            output: 1024,
        },
        snapshot_max_entries: 10_000,
    }
}

#[test]
fn full_local_image_id_requires_equal_config_and_manifest_identity() {
    let root = tempfile::tempdir().unwrap();
    let mut profile = config(
        &std::env::current_exe().unwrap(),
        &root.path().join("identity.json"),
    );
    let id = format!("sha256:{}", "c".repeat(64));
    profile.image = id.clone();
    profile.image_identity.manifest_digest = id.clone();
    profile.image_identity.config_digest = id.clone();
    let identity=serde_json::to_vec(&serde_json::json!({"schema_revision":"v0.20.0-image-identity-v1","image":id,"platform":"linux/amd64","index_digest":null,"manifest_digest":id,"config_digest":id})).unwrap();
    profile.image_identity.metadata_sha256 = format!("{:x}", Sha256::digest(&identity));
    let image = serde_json::json!({"Id":id,"RepoDigests":[],"Os":"linux","Architecture":"amd64","Config":{"Healthcheck":null,"Volumes":null}});
    profile
        .validate()
        .expect("complete local image ID is immutable");
    parse_docker_image_identity(&serde_json::to_vec(&image).unwrap(), &identity, &profile)
        .expect("exact locally pinned image accepted");
    profile.image_identity.manifest_digest = format!("sha256:{}", "a".repeat(64));
    assert!(profile.validate().is_err());
    profile.image_identity.manifest_digest = id.clone();
    profile.image_identity.index_digest = Some(id.clone());
    assert!(profile.validate().is_err());
    profile.image_identity.index_digest = None;
    for bad in [
        "latest".into(),
        "sha256:1234".into(),
        format!("sha256:{}", "C".repeat(64)),
    ] {
        profile.image = bad;
        assert!(profile.validate().is_err());
    }
    profile.image = id;
    let mut wrong = image;
    wrong["Id"] = serde_json::json!(format!("sha256:{}", "d".repeat(64)));
    assert!(
        parse_docker_image_identity(&serde_json::to_vec(&wrong).unwrap(), &identity, &profile)
            .is_err()
    );
}

const CANARY_ID: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

#[derive(Clone, Copy)]
enum CanaryCreateOutcome {
    Valid,
    Malformed,
    TransportError,
}

struct ScriptedCanaryControl {
    create: CanaryCreateOutcome,
    inspect_error: bool,
    foreign: bool,
    remove_error: bool,
    absence: Result<bool, SandboxErrorCode>,
    removed: Mutex<Vec<String>>,
}

impl ScriptedCanaryControl {
    fn owned(create: CanaryCreateOutcome) -> Self {
        Self {
            create,
            inspect_error: false,
            foreign: false,
            remove_error: false,
            absence: Ok(true),
            removed: Mutex::new(Vec::new()),
        }
    }
}

#[async_trait]
impl DockerPrepareControl for ScriptedCanaryControl {
    async fn create(
        &self,
        _invocation: DockerInvocation,
    ) -> Result<DockerCommandOutput, SandboxRuntimeError> {
        unreachable!("canary uses create_canary")
    }

    async fn inspect(
        &self,
        _container_id: &str,
    ) -> Result<DockerCommandOutput, SandboxRuntimeError> {
        unreachable!("canary uses inspect_canary")
    }

    async fn discover_create(
        &self,
        identity: &DockerCreateRecoveryIdentity,
    ) -> Result<Vec<DockerReconcileObservation>, SandboxRuntimeError> {
        let mut labels = identity.expected_labels().clone();
        if self.foreign {
            labels.insert(
                "io.zen-agent.probe".to_owned(),
                uuid::Uuid::new_v4().to_string(),
            );
        }
        Ok(vec![DockerReconcileObservation::new(
            CANARY_ID.to_owned(),
            DockerArtifactState::Prepared,
            labels,
        )?])
    }

    async fn remove(&self, container_id: &str) -> Result<(), SandboxRuntimeError> {
        self.removed.lock().unwrap().push(container_id.to_owned());
        if self.remove_error {
            Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::TerminationFailed,
            ))
        } else {
            Ok(())
        }
    }

    async fn verify_absent(&self, _container_id: &str) -> Result<bool, SandboxRuntimeError> {
        self.absence.map_err(SandboxRuntimeError::from_code)
    }
}

#[async_trait]
impl DockerCanaryControl for ScriptedCanaryControl {
    async fn create_canary(
        &self,
        _identity: &DockerCreateRecoveryIdentity,
    ) -> Result<DockerCommandOutput, SandboxRuntimeError> {
        match self.create {
            CanaryCreateOutcome::Valid => Ok(DockerCommandOutput {
                exit_code: 0,
                stdout: format!("{CANARY_ID}\n").into_bytes(),
                stderr: Vec::new(),
            }),
            CanaryCreateOutcome::Malformed => Ok(DockerCommandOutput {
                exit_code: 0,
                stdout: b"not/a/container\n".to_vec(),
                stderr: Vec::new(),
            }),
            CanaryCreateOutcome::TransportError => Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::BackendUnavailable,
            )),
        }
    }

    async fn inspect_canary(
        &self,
        _container_id: &str,
    ) -> Result<DockerCommandOutput, SandboxRuntimeError> {
        if self.inspect_error {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::BackendUnavailable,
            ));
        }
        Ok(DockerCommandOutput {
            exit_code: 0,
            stdout: include_bytes!("fixtures/v0200-m2-docker-canary-inspect.json").to_vec(),
            stderr: Vec::new(),
        })
    }
}

#[test]
fn every_operation_uses_exact_cli_endpoint_empty_config_and_no_shell() {
    let cli = std::env::current_exe().unwrap();
    let root = tempfile::tempdir().unwrap();
    let profile = config(&cli, &root.path().join("identity.json"));
    let control_dir = root.path().join("docker-config");
    std::fs::create_dir(&control_dir).unwrap();
    let canary = DockerCreateRecoveryIdentity::canary(
        "service-a",
        7,
        uuid::Uuid::parse_str("00000000-0000-4000-8000-000000000004").unwrap(),
    )
    .unwrap();
    for operation in [
        DockerOperation::Version,
        DockerOperation::ImageInspect,
        DockerOperation::CanaryCreate(canary.clone()),
        DockerOperation::ContainerInspect("container123".to_owned()),
        DockerOperation::CopyOutput("container123".to_owned()),
        DockerOperation::Remove("container123".to_owned()),
    ] {
        let invocation =
            build_docker_invocation(&profile, &control_dir, operation.clone()).unwrap();
        assert_eq!(invocation.program(), cli);
        assert!(invocation.env_clear());
        assert_eq!(
            &invocation.argv()[..2],
            ["--host", "unix:///var/run/docker.sock"]
        );
        assert_eq!(invocation.argv()[2], "--config");
        assert_eq!(PathBuf::from(&invocation.argv()[3]), control_dir);
        assert!(!invocation
            .argv()
            .iter()
            .any(|arg| ["pull", "build", "login"].contains(&arg.as_str())));
        assert!(!invocation
            .argv()
            .iter()
            .any(|arg| arg.contains([';', '|', '&', '`'])));
        if matches!(operation, DockerOperation::CanaryCreate(_)) {
            for required in [
                "--cap-drop=ALL",
                "--security-opt=no-new-privileges=true",
                "--pids-limit=32",
                "--memory=512m",
                "--memory-swap=512m",
                "--cpus=1.000",
                "--user=65532:65532",
                "--tmpfs=/tmp:rw,noexec,nosuid,nodev,size=64m,nr_inodes=4096",
            ] {
                assert!(invocation.argv().iter().any(|arg| arg == required));
            }
        }
        if matches!(operation, DockerOperation::CopyOutput(_)) {
            assert_eq!(&invocation.argv()[4..], ["cp", "container123:/output", "-"]);
        }
    }
}

#[test]
fn canary_create_recovery_identity_uses_closed_non_secret_labels() {
    let cli = std::env::current_exe().unwrap();
    let root = tempfile::tempdir().unwrap();
    let profile = config(&cli, &root.path().join("identity.json"));
    let control_dir = root.path().join("docker-config");
    std::fs::create_dir(&control_dir).unwrap();
    let probe = uuid::Uuid::parse_str("00000000-0000-4000-8000-000000000004").unwrap();
    let identity = DockerCreateRecoveryIdentity::canary("service-a", 7, probe).unwrap();
    let invocation = build_docker_invocation(
        &profile,
        &control_dir,
        DockerOperation::CanaryCreate(identity.clone()),
    )
    .unwrap();

    assert!(identity.name().starts_with("zen-m2-"));
    assert!(identity.name().len() <= 63);
    assert_eq!(
        identity.expected_labels(),
        &BTreeMap::from([
            ("io.zen-agent.schema".to_owned(), "v0.20.0-m2".to_owned()),
            ("io.zen-agent.service".to_owned(), "service-a".to_owned()),
            ("io.zen-agent.generation".to_owned(), "7".to_owned()),
            ("io.zen-agent.kind".to_owned(), "canary".to_owned()),
            ("io.zen-agent.probe".to_owned(), probe.to_string()),
        ])
    );
    assert!(!identity
        .expected_labels()
        .keys()
        .any(|name| name.contains("owner") || name.contains("nonce") || name.contains("secret")));
    assert_eq!(
        invocation
            .argv()
            .iter()
            .filter(|argument| argument.as_str() == format!("--name={}", identity.name()))
            .count(),
        1
    );
    for (name, value) in identity.expected_labels() {
        assert!(invocation
            .argv()
            .contains(&format!("--label={name}={value}")));
    }
    assert!(DockerCreateRecoveryIdentity::canary("service\nforeign", 7, probe).is_err());
    assert!(DockerCreateRecoveryIdentity::canary("service-a", 0, probe).is_err());
}

#[test]
fn create_recovery_discovery_filters_only_exact_name_before_label_attestation() {
    let cli = std::env::current_exe().unwrap();
    let root = tempfile::tempdir().unwrap();
    let profile = config(&cli, &root.path().join("identity.json"));
    let control_dir = root.path().join("docker-config");
    std::fs::create_dir(&control_dir).unwrap();
    let identity = DockerCreateRecoveryIdentity::canary(
        "service-a",
        7,
        uuid::Uuid::parse_str("00000000-0000-4000-8000-000000000004").unwrap(),
    )
    .unwrap();
    let invocation = build_docker_invocation(
        &profile,
        &control_dir,
        DockerOperation::DiscoverCreate(identity.clone()),
    )
    .unwrap();
    let filters = invocation
        .argv()
        .windows(2)
        .filter_map(|pair| (pair[0] == "--filter").then_some(pair[1].as_str()))
        .collect::<BTreeSet<_>>();

    assert_eq!(
        filters,
        BTreeSet::from([format!("name=^/{}$", identity.name())])
            .iter()
            .map(String::as_str)
            .collect()
    );
}

#[test]
fn create_recovery_discovery_is_bounded_to_sixteen_unique_ids() {
    let ids = (0..16)
        .map(|index| format!("{index:064x}"))
        .collect::<Vec<_>>();
    let sixteen = format!("{}\n", ids.join("\n"));
    assert_eq!(
        parse_docker_create_discovery_ids(sixteen.as_bytes()).unwrap(),
        ids
    );

    let seventeen = format!("{}{:064x}\n", sixteen, 16);
    assert!(parse_docker_create_discovery_ids(seventeen.as_bytes()).is_err());
    let duplicate = format!("{0}\n{0}\n", "e".repeat(64));
    assert!(parse_docker_create_discovery_ids(duplicate.as_bytes()).is_err());
}

#[test]
fn image_inspect_projects_absent_optional_config_keys_as_null() {
    let cli = std::env::current_exe().unwrap();
    let root = tempfile::tempdir().unwrap();
    let profile = config(&cli, &root.path().join("identity.json"));
    let control_dir = root.path().join("docker-config");
    std::fs::create_dir(&control_dir).unwrap();

    let invocation =
        build_docker_invocation(&profile, &control_dir, DockerOperation::ImageInspect).unwrap();
    let projection = invocation.argv().get(7).expect("image inspect format");

    assert!(projection.contains(r#"index .Config "Healthcheck""#));
    assert!(projection.contains(r#"index .Config "Volumes""#));
}

#[test]
fn hostile_parent_environment_is_rejected_before_invocation() {
    let cli = std::env::current_exe().unwrap();
    let root = tempfile::tempdir().unwrap();
    let profile = config(&cli, &root.path().join("identity.json"));
    let control_dir = root.path().join("docker-config");
    std::fs::create_dir(&control_dir).unwrap();
    for name in [
        "DOCKER_HOST",
        "DOCKER_CONTEXT",
        "DOCKER_CONFIG",
        "HTTP_PROXY",
        "https_proxy",
    ] {
        let parent = BTreeMap::from([(name.to_owned(), "hostile".to_owned())]);
        assert_eq!(
            zen_agent_adapters::reject_hostile_docker_environment(&parent).unwrap_err(),
            DockerTransportError::HostileEnvironment
        );
    }
    zen_agent_adapters::reject_hostile_docker_environment(&BTreeMap::new()).unwrap();
    build_docker_invocation(&profile, &control_dir, DockerOperation::Version).unwrap();
}

#[test]
fn strict_version_and_image_identity_projection_rejects_mutations() {
    let version = include_bytes!("fixtures/v0200-m2-docker-version.json");
    let parsed = parse_docker_version_identity(version).unwrap();
    assert_eq!(parsed.server_api_version(), "1.47");
    assert_eq!(parsed.platform(), "linux/amd64");
    assert_eq!(
        parse_docker_info_storage_driver(br#"{"Driver":"overlay2"}"#).unwrap(),
        "overlay2"
    );

    for mutate in [
        |value: &mut serde_json::Value| value["Server"]["Os"] = serde_json::json!("windows"),
        |value: &mut serde_json::Value| value["Server"]["ApiVersion"] = serde_json::json!(null),
        |value: &mut serde_json::Value| value["unexpected"] = serde_json::json!(true),
    ] {
        let mut value: serde_json::Value = serde_json::from_slice(version).unwrap();
        mutate(&mut value);
        assert!(parse_docker_version_identity(&serde_json::to_vec(&value).unwrap()).is_err());
    }

    let cli = std::env::current_exe().unwrap();
    let root = tempfile::tempdir().unwrap();
    let mut profile = config(&cli, &root.path().join("identity.json"));
    let image = include_bytes!("fixtures/v0200-m2-docker-image-inspect.json");
    let identity = include_bytes!("fixtures/v0200-m2-image-identity-manifest.json");
    profile.image_identity.metadata_sha256 = format!("{:x}", Sha256::digest(identity));
    parse_docker_image_identity(image, identity, &profile).unwrap();
    for (target, field, replacement) in [
        (
            "image",
            "Id",
            serde_json::json!(format!("sha256:{}", "e".repeat(64))),
        ),
        ("image", "RepoDigests", serde_json::json!([])),
        ("image", "Architecture", serde_json::json!("arm64")),
        (
            "config",
            "Healthcheck",
            serde_json::json!({"Test":["NONE"]}),
        ),
        ("config", "Volumes", serde_json::json!({"/data":{}})),
        (
            "manifest",
            "config_digest",
            serde_json::json!(format!("sha256:{}", "e".repeat(64))),
        ),
    ] {
        let mut image_value: serde_json::Value = serde_json::from_slice(image).unwrap();
        let mut manifest_value: serde_json::Value = serde_json::from_slice(identity).unwrap();
        match target {
            "image" => image_value[field] = replacement,
            "config" => image_value["Config"][field] = replacement,
            _ => manifest_value[field] = replacement,
        }
        assert!(
            parse_docker_image_identity(
                &serde_json::to_vec(&image_value).unwrap(),
                &serde_json::to_vec(&manifest_value).unwrap(),
                &profile,
            )
            .is_err(),
            "mutation {target}.{field} was accepted"
        );
    }

    profile.image_identity.metadata_sha256 = "d".repeat(64);
    assert!(parse_docker_image_identity(image, identity, &profile).is_err());
}

#[test]
fn cli_hash_is_read_from_a_stable_open_file_handle() {
    let root = tempfile::tempdir().unwrap();
    let cli = root.path().join("docker-cli");
    std::fs::write(&cli, b"trusted-cli-v1").unwrap();
    let mut profile = config(&cli, &root.path().join("identity.json"));
    profile.control.cli_sha256 = Some(format!("{:x}", Sha256::digest(b"trusted-cli-v1" as &[u8])));

    verify_cli_file_identity(&profile).unwrap();
    std::fs::write(&cli, b"tampered-cli").unwrap();
    assert!(verify_cli_file_identity(&profile).is_err());
}

#[test]
fn control_identity_reads_use_the_no_follow_stable_opener() {
    let source = include_str!("../src/sandbox/docker/control.rs");
    assert!(
        !source.contains("std::fs::File::open(path)"),
        "CLI and identity-manifest paths must not be reopened with a follow-capable handle"
    );
    assert!(source.contains("open_regular_file_no_follow(path)"));
}

#[test]
fn canary_projection_proves_only_inspected_controls() {
    let root = tempfile::tempdir().unwrap();
    let profile = config(
        &std::env::current_exe().unwrap(),
        &root.path().join("identity.json"),
    );
    let bytes = include_bytes!("fixtures/v0200-m2-docker-canary-inspect.json");
    let expected_id = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let parsed = parse_docker_canary_identity(bytes, expected_id, &profile).unwrap();
    assert!(parsed
        .daemon_controls
        .is_superset(&zen_agent_domain::CapabilitySet::new([
            zen_agent_domain::SandboxControl::ReadOnlyRoot,
            zen_agent_domain::SandboxControl::NetworkIsolation,
            zen_agent_domain::SandboxControl::MemoryLimit,
            zen_agent_domain::SandboxControl::RunAsNonRoot,
        ])));
    assert!(!parsed
        .daemon_controls
        .is_superset(&zen_agent_domain::CapabilitySet::new([
            zen_agent_domain::SandboxControl::FilesystemPolicy,
            zen_agent_domain::SandboxControl::EnvironmentAllowlist,
            zen_agent_domain::SandboxControl::SuspendedStart,
            zen_agent_domain::SandboxControl::DiskLimit,
            zen_agent_domain::SandboxControl::ScratchLimit,
            zen_agent_domain::SandboxControl::WallClockLimit,
            zen_agent_domain::SandboxControl::InputLimit,
            zen_agent_domain::SandboxControl::OutputLimit,
        ])));
    assert!(docker_adapter_supported_controls(&parsed).is_superset(
        &zen_agent_domain::CapabilitySet::new([
            zen_agent_domain::SandboxControl::FilesystemPolicy,
            zen_agent_domain::SandboxControl::EnvironmentAllowlist,
            zen_agent_domain::SandboxControl::SuspendedStart,
            zen_agent_domain::SandboxControl::DiskLimit,
            zen_agent_domain::SandboxControl::ScratchLimit,
            zen_agent_domain::SandboxControl::WallClockLimit,
            zen_agent_domain::SandboxControl::InputLimit,
            zen_agent_domain::SandboxControl::OutputLimit,
        ])
    ));

    for enabled in [
        "no-new-privileges",
        "no-new-privileges:true",
        "no-new-privileges=true",
    ] {
        let mut value: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        value["security_opt"] = serde_json::json!([enabled]);
        assert!(parse_docker_canary_identity(
            &serde_json::to_vec(&value).unwrap(),
            expected_id,
            &profile
        )
        .is_ok());
    }
    for disabled in ["no-new-privileges:false", "no-new-privileges=false"] {
        let mut value: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        value["security_opt"] = serde_json::json!([disabled]);
        assert!(parse_docker_canary_identity(
            &serde_json::to_vec(&value).unwrap(),
            expected_id,
            &profile
        )
        .is_err());
    }

    for (field, replacement) in [
        ("read_only_rootfs", serde_json::json!(false)),
        ("network_mode", serde_json::json!("bridge")),
        ("memory_swap", serde_json::json!(-1)),
        ("user", serde_json::json!("0:0")),
        ("mounts", serde_json::json!([{"Destination":"/dev/shm"}])),
    ] {
        let mut value: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        value[field] = replacement;
        assert!(parse_docker_canary_identity(
            &serde_json::to_vec(&value).unwrap(),
            expected_id,
            &profile
        )
        .is_err());
    }
}

fn canary_recovery_identity() -> DockerCreateRecoveryIdentity {
    DockerCreateRecoveryIdentity::canary(
        "service-a",
        7,
        uuid::Uuid::parse_str("00000000-0000-4000-8000-000000000004").unwrap(),
    )
    .unwrap()
}

#[tokio::test]
async fn verified_canary_is_removed_and_proven_absent() {
    let root = tempfile::tempdir().unwrap();
    let profile = config(
        &std::env::current_exe().unwrap(),
        &root.path().join("identity.json"),
    );
    let control = ScriptedCanaryControl::owned(CanaryCreateOutcome::Valid);

    let canary = create_verified_docker_canary(&profile, &canary_recovery_identity(), &control)
        .await
        .unwrap();

    assert_eq!(canary.container_id, CANARY_ID);
    assert_eq!(*control.removed.lock().unwrap(), [CANARY_ID]);
}

#[tokio::test]
async fn canary_cleanup_recovers_malformed_create_and_inspect_failure() {
    let root = tempfile::tempdir().unwrap();
    let profile = config(
        &std::env::current_exe().unwrap(),
        &root.path().join("identity.json"),
    );
    for control in [
        ScriptedCanaryControl::owned(CanaryCreateOutcome::Malformed),
        ScriptedCanaryControl {
            inspect_error: true,
            ..ScriptedCanaryControl::owned(CanaryCreateOutcome::Valid)
        },
        ScriptedCanaryControl::owned(CanaryCreateOutcome::TransportError),
    ] {
        let error = create_verified_docker_canary(&profile, &canary_recovery_identity(), &control)
            .await
            .unwrap_err();
        assert_eq!(error.code(), SandboxErrorCode::BackendUnavailable);
        assert_eq!(*control.removed.lock().unwrap(), [CANARY_ID]);
    }
}

#[tokio::test]
async fn canary_cleanup_uncertainty_takes_precedence() {
    let root = tempfile::tempdir().unwrap();
    let profile = config(
        &std::env::current_exe().unwrap(),
        &root.path().join("identity.json"),
    );
    for control in [
        ScriptedCanaryControl {
            remove_error: true,
            ..ScriptedCanaryControl::owned(CanaryCreateOutcome::Valid)
        },
        ScriptedCanaryControl {
            absence: Ok(false),
            ..ScriptedCanaryControl::owned(CanaryCreateOutcome::Valid)
        },
        ScriptedCanaryControl {
            absence: Err(SandboxErrorCode::ReconcileFailed),
            ..ScriptedCanaryControl::owned(CanaryCreateOutcome::Valid)
        },
        ScriptedCanaryControl {
            foreign: true,
            ..ScriptedCanaryControl::owned(CanaryCreateOutcome::Valid)
        },
    ] {
        let error = create_verified_docker_canary(&profile, &canary_recovery_identity(), &control)
            .await
            .unwrap_err();
        assert_eq!(error.code(), SandboxErrorCode::TerminationFailed);
        if control.foreign {
            assert!(control.removed.lock().unwrap().is_empty());
        }
    }
}

#[test]
fn container_absence_requires_the_exact_daemon_not_found_proof() {
    let id = "0".repeat(64);
    let output = |exit_code, stdout: &[u8], stderr: Vec<u8>| DockerCommandOutput {
        exit_code,
        stdout: stdout.to_vec(),
        stderr,
    };
    let exact = format!("Error response from daemon: No such container: {id}\n").into_bytes();
    assert!(docker_container_is_absent(&output(1, b"", exact), &id));
    let exact = format!("Error response from daemon: No such container: {id}\n").into_bytes();
    assert!(docker_container_is_absent(&output(1, b"\n", exact), &id));
    let exact = format!("Error response from daemon: No such container: {id}\r\n").into_bytes();
    assert!(docker_container_is_absent(&output(1, b"\r\n", exact), &id));
    assert!(docker_container_is_absent(
        &output(
            1,
            b"",
            format!("Error: No such container: {id}\r\n").into_bytes(),
        ),
        &id
    ));
    assert!(!docker_container_is_absent(
        &output(
            1,
            b"",
            b"error during connect: Access is denied.\n".to_vec()
        ),
        &id
    ));
    assert!(!docker_container_is_absent(
        &output(1, b"", Vec::new()),
        &id
    ));
    assert!(!docker_container_is_absent(
        &output(
            1,
            b"",
            format!(
                "Error response from daemon: No such container: {}\n",
                "1".repeat(64)
            )
            .into_bytes(),
        ),
        &id
    ));
    assert!(!docker_container_is_absent(
        &output(0, b"{}", Vec::new()),
        &id
    ));
    assert!(!docker_container_is_absent(
        &output(
            1,
            b" ",
            format!("Error response from daemon: No such container: {id}\n").into_bytes(),
        ),
        &id
    ));
}

#[tokio::test]
#[ignore = "requires operator-installed local Docker CLI and daemon; no pull/build"]
async fn production_version_projection_is_accepted_by_real_docker_cli() {
    use zen_agent_adapters::{DockerCliTransport, ProcessDockerCliTransport};
    let cli = PathBuf::from(std::env::var("ZEN_AGENT_M2_DOCKER_CLI").expect("fixed Docker CLI"));
    let root = tempfile::tempdir().unwrap();
    let mut profile = config(&cli, &root.path().join("identity.json"));
    profile.control.endpoint =
        std::env::var("ZEN_AGENT_M2_ENDPOINT").expect("explicit local endpoint");
    let invocation =
        build_docker_invocation(&profile, root.path(), DockerOperation::Version).unwrap();
    let output = ProcessDockerCliTransport.output(invocation).await.unwrap();
    assert_eq!(
        output.exit_code,
        0,
        "real CLI rejected production template: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    parse_docker_version_identity(&output.stdout).unwrap();
    let invocation = build_docker_invocation(&profile, root.path(), DockerOperation::Info).unwrap();
    let output = ProcessDockerCliTransport.output(invocation).await.unwrap();
    assert_eq!(
        output.exit_code,
        0,
        "real CLI rejected production info template: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    parse_docker_info_storage_driver(&output.stdout).unwrap();
}

#[tokio::test]
async fn m1_authorized_request_survives_the_real_activation_codec() {
    use zen_agent_domain::SandboxRequestIdentity;
    use zen_agent_sandbox_protocol::{
        read_frame, write_frame, ActivationMode, Frame, ProtocolLimits,
    };
    let argv = vec![
        "/.zen-bundle/bin/tool".to_owned(),
        "literal argument".to_owned(),
    ];
    let stdin = b"approved input".to_vec();
    let identity = SandboxRequestIdentity::from_normalized(
        &argv,
        zen_agent_domain::SecurityDigest::parse(format!("sha256:{:x}", Sha256::digest(&stdin)))
            .unwrap(),
        stdin.len() as u64,
    )
    .unwrap();
    let frame = Frame::Activate {
        request_digest: identity.request_digest().as_str().to_owned(),
        mode: ActivationMode::OneShot,
        argv,
        working_directory: "/workspace".to_owned(),
        environment: BTreeMap::new(),
        max_output_bytes: 4096,
        ttl_ms: None,
        stdin,
    };
    let limits = ProtocolLimits::new(65536, 1048576, 1048576, 16777216).unwrap();
    let mut wire = Vec::new();
    write_frame(&mut wire, &frame, limits)
        .await
        .expect("M1 authority digest must not be compared with the transport payload digest");
    assert_eq!(
        read_frame(&mut std::io::Cursor::new(&wire), limits)
            .await
            .unwrap(),
        frame
    );
    // Tampering serialized transport bytes must fail even with unchanged M1 authority.
    *wire.last_mut().unwrap() ^= 1;
    assert!(read_frame(&mut std::io::Cursor::new(&wire), limits)
        .await
        .is_err());
}
