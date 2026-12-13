use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use sha2::{Digest, Sha256};
use zen_agent_adapters::{
    activate_prepared_docker_one_shot, activate_prepared_docker_process_session,
    build_docker_create_invocation, collect_successful_docker_lease,
    inspect_docker_service_root_policy, prepare_stopped_docker_container,
    terminate_prepared_docker_lease, verify_docker_prepared_inspect,
    DockerActivationEnvironmentProvider, DockerArtifactState, DockerAttachedProcess,
    DockerCliTransport, DockerCommandOutput, DockerInvocation, DockerLifecycleControl,
    DockerPrepareControl, DockerPreparedLease, DockerPreparedSpecInput, DockerReconcileObservation,
    DockerRecoveryControl, DockerSandboxRuntime, DockerSnapshotStore,
    DockerSuccessfulOutputControl, DockerTransportError, ResolvedActivationEnvironment,
};
use zen_agent_core::{
    DockerContainerIdentityProfileConfig, DockerControlProfileConfig, DockerDaemonProfile,
    DockerImageIdentityProfileConfig, DockerInodeLimitProfileConfig, DockerPullPolicyProfile,
    DockerSandboxProfileConfig, NetworkProfile, WorkspaceMountProfile,
};
use zen_agent_domain::{
    ApprovalMode, ApprovalScope, BackendGeneration, BoundedStdioExchange, CapabilitySet,
    EnvironmentPolicy, ExecutionIdentity, ExecutionMode, ExecutionOrigin, LeaseNonce,
    LeaseOwnerToken, MountAccess, MountRule, NetworkMode, ProcessOperationKind, ProcessPolicy,
    ReconcileRequest, ResourceBinding, ResourceIdentity, ResourceLimits, RiskAssessment, RiskClass,
    SandboxAttestation, SandboxControl, SandboxErrorCode, SandboxExecRequest, SandboxExecutionPlan,
    SandboxExecutionPlanInput, SandboxLeaseId, SandboxLeaseState, SandboxPrepareRequest,
    SandboxRequestIdentity, SandboxRuntimeError, SandboxTermination, SecurityDigest,
};
use zen_agent_ports::SandboxRuntimePort;
use zen_agent_sandbox_protocol::{Frame, ProtocolLimits};

fn digest(fill: char) -> SecurityDigest {
    SecurityDigest::parse(format!("sha256:{}", fill.to_string().repeat(64))).unwrap()
}

fn bytes_digest(bytes: &[u8]) -> SecurityDigest {
    SecurityDigest::parse(format!("sha256:{:x}", Sha256::digest(bytes))).unwrap()
}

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

fn profile_limits() -> ResourceLimits {
    ResourceLimits::new(
        1000,
        512 * 1024 * 1024,
        32,
        64 * 1024 * 1024,
        64 * 1024 * 1024,
        8 * 1024 * 1024,
        4 * 1024 * 1024,
        120_000,
        1_048_576,
        65_536,
    )
    .unwrap()
}

fn service_policy(root: &std::path::Path) -> zen_agent_adapters::DockerServiceRootPolicy {
    #[cfg(windows)]
    protect_fixture_dacl(root);
    inspect_docker_service_root_policy(root).unwrap()
}

fn write_bundle_fixture(root: &std::path::Path) {
    write_bundle_fixture_with_payload(root, &static_elf_fixture());
}

fn write_bundle_fixture_with_payload(root: &std::path::Path, entry: &[u8]) {
    write_bundle_fixture_with_entry(root, "tool", entry);
}

fn write_bundle_fixture_with_entry(root: &std::path::Path, manifest_entry: &str, entry: &[u8]) {
    std::fs::create_dir_all(root).unwrap();
    std::fs::write(root.join(manifest_entry), entry).unwrap();
    if manifest_entry != "tool" {
        std::fs::write(root.join("tool"), entry).unwrap();
    }
    let manifest = serde_json::json!({
        "schema_revision": "v0.20.0-workload-bundle-v1",
        "platform": "linux",
        "entry": manifest_entry,
        "entry_sha256": format!("sha256:{:x}", Sha256::digest(entry)),
        "interpreter": null,
        "dependencies": []
    });
    std::fs::write(
        root.join("manifest.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
}

fn static_elf_fixture() -> Vec<u8> {
    let mut bytes = vec![0_u8; 120];
    let file_size = bytes.len() as u64;
    bytes[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    bytes[16..18].copy_from_slice(&2_u16.to_le_bytes());
    bytes[18..20].copy_from_slice(&62_u16.to_le_bytes());
    bytes[20..24].copy_from_slice(&1_u32.to_le_bytes());
    bytes[24..32].copy_from_slice(&0x40_0000_u64.to_le_bytes());
    bytes[32..40].copy_from_slice(&64_u64.to_le_bytes());
    bytes[52..54].copy_from_slice(&64_u16.to_le_bytes());
    bytes[54..56].copy_from_slice(&56_u16.to_le_bytes());
    bytes[56..58].copy_from_slice(&1_u16.to_le_bytes());
    bytes[64..68].copy_from_slice(&1_u32.to_le_bytes());
    bytes[68..72].copy_from_slice(&5_u32.to_le_bytes());
    bytes[72..80].copy_from_slice(&0_u64.to_le_bytes());
    bytes[80..88].copy_from_slice(&0x40_0000_u64.to_le_bytes());
    bytes[88..96].copy_from_slice(&0x40_0000_u64.to_le_bytes());
    bytes[96..104].copy_from_slice(&file_size.to_le_bytes());
    bytes[104..112].copy_from_slice(&file_size.to_le_bytes());
    bytes[112..120].copy_from_slice(&0x1000_u64.to_le_bytes());
    bytes
}

fn fixed_pe_fixture() -> Vec<u8> {
    let mut bytes = vec![0_u8; 128];
    bytes[..2].copy_from_slice(b"MZ");
    bytes[0x3c..0x40].copy_from_slice(&0x40_u32.to_le_bytes());
    bytes[0x40..0x44].copy_from_slice(b"PE\0\0");
    bytes[0x44..0x46].copy_from_slice(&0x8664_u16.to_le_bytes());
    bytes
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
    let wide_path = root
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

#[test]
fn create_argv_is_complete_deterministic_and_contains_no_raw_authority() {
    let root = tempfile::tempdir().unwrap();
    let snapshot = root.path().join("snapshot").join("abc");
    let control = root.path().join("control");
    write_bundle_fixture(&snapshot);
    std::fs::create_dir(&control).unwrap();
    for name in ["hosts", "hostname", "resolv.conf"] {
        std::fs::write(control.join(name), b"").unwrap();
    }
    let input = DockerPreparedSpecInput::new(
        "00000000-0000-4000-8000-000000000001",
        "00000000-0000-4000-8000-000000000002",
        digest('1'),
        digest('2'),
        digest('3'),
        7,
        "service-a",
        &snapshot,
        &snapshot,
        &control,
        false,
    )
    .unwrap()
    .with_resource_limits(profile_limits())
    .unwrap();
    let invocation = build_docker_create_invocation(
        &profile(
            &std::env::current_exe().unwrap(),
            &root.path().join("identity.json"),
        ),
        &root.path().join("docker-config"),
        &input,
    )
    .unwrap();
    let argv = invocation.argv();
    for required in [
        "create",
        "--pull=never",
        "--interactive",
        "--network=none",
        "--read-only",
        "--no-healthcheck",
        "--cap-drop=ALL",
        "--security-opt=no-new-privileges",
        "--ipc=none",
        "--env=PATH=",
        "--user=65532:65532",
        "--pids-limit=3",
        "--memory=536870912",
        "--memory-swap=536870912",
        "--cpus=1.000",
        "--tmpfs=/tmp:rw,noexec,nosuid,nodev,size=67108864,nr_inodes=4096",
        "--tmpfs=/scratch:rw,noexec,nosuid,nodev,size=8388608,nr_inodes=2048",
        "--tmpfs=/output:rw,noexec,nosuid,nodev,size=4194304,nr_inodes=1024",
        "--entrypoint=/usr/local/bin/zen-agent-sandbox-init",
    ] {
        assert_eq!(
            argv.iter().filter(|arg| arg.as_str() == required).count(),
            1,
            "{required}"
        );
    }
    assert_eq!(
        argv.iter()
            .filter(|arg| arg.as_str() == "--pull=never")
            .count(),
        1
    );
    assert!(!argv
        .iter()
        .any(|arg| arg == "pull" || arg == "build" || arg == "login"));
    assert!(!argv.iter().any(|arg| arg.starts_with("--storage-opt")));
    assert!(argv.iter().any(|arg| arg
        == &format!(
            "--mount=type=bind,source={},target=/.zen-bundle,readonly",
            snapshot.display()
        )));
    assert_eq!(
        &argv[argv.len() - 3..],
        [
            &profile(
                &std::env::current_exe().unwrap(),
                &root.path().join("identity.json")
            )
            .image,
            "--protocol",
            "v1"
        ]
    );
}

#[test]
fn deterministic_create_recovery_identity() {
    let root = tempfile::tempdir().unwrap();
    let snapshot = root.path().join("snapshot").join("abc");
    let control = root.path().join("control");
    write_bundle_fixture(&snapshot);
    std::fs::create_dir(&control).unwrap();
    for name in ["hosts", "hostname", "resolv.conf"] {
        std::fs::write(control.join(name), b"").unwrap();
    }
    let make_input = |lease: &str, generation: u64| {
        DockerPreparedSpecInput::new(
            "00000000-0000-4000-8000-000000000001",
            lease,
            digest('1'),
            digest('2'),
            digest('3'),
            generation,
            "service-a",
            &snapshot,
            &snapshot,
            &control,
            false,
        )
        .unwrap()
        .with_resource_limits(profile_limits())
        .unwrap()
    };
    let input = make_input("00000000-0000-4000-8000-000000000002", 7);
    let first = input.recovery_identity().unwrap();
    let second = input.recovery_identity().unwrap();
    let other_lease = make_input("00000000-0000-4000-8000-000000000003", 7)
        .recovery_identity()
        .unwrap();
    let other_generation = make_input("00000000-0000-4000-8000-000000000002", 8)
        .recovery_identity()
        .unwrap();

    assert_eq!(first, second);
    assert_ne!(first, other_lease);
    assert_ne!(first, other_generation);
    assert!(first.name().starts_with("zen-m2-"));
    assert!(first.name().len() <= 63);
    let expected_digest = format!(
        "{:x}",
        Sha256::digest(
            b"prepared\x00service-a\x0000000000-0000-4000-8000-000000000001\x0000000000-0000-4000-8000-000000000002\x007"
        )
    );
    assert_eq!(first.name(), format!("zen-m2-{}", &expected_digest[..40]));
    assert!(first
        .name()
        .chars()
        .all(|character| character.is_ascii_lowercase()
            || character.is_ascii_digit()
            || character == '-'));
    assert_eq!(first.expected_labels(), &input.labels());

    let profile = profile(
        &std::env::current_exe().unwrap(),
        &root.path().join("identity.json"),
    );
    let invocation =
        build_docker_create_invocation(&profile, &root.path().join("docker-config"), &input)
            .unwrap();
    let name = format!("--name={}", first.name());
    let name_positions = invocation
        .argv()
        .iter()
        .enumerate()
        .filter_map(|(index, argument)| (argument == &name).then_some(index))
        .collect::<Vec<_>>();
    let image_position = invocation
        .argv()
        .iter()
        .position(|argument| argument == &profile.image)
        .unwrap();
    assert_eq!(name_positions.len(), 1);
    assert!(name_positions[0] < image_position);
    assert!(!first.name().contains(digest('1').as_str()));
    assert!(!first.name().contains(digest('2').as_str()));
}

#[test]
fn create_argv_uses_narrow_plan_limits_instead_of_profile_ceilings() {
    let root = tempfile::tempdir().unwrap();
    let snapshot = root.path().join("snapshot").join("abc");
    let control = root.path().join("control");
    write_bundle_fixture(&snapshot);
    std::fs::create_dir(&control).unwrap();
    for name in ["hosts", "hostname", "resolv.conf"] {
        std::fs::write(control.join(name), b"").unwrap();
    }
    let limits = ResourceLimits::new(
        500,
        64 * 1024 * 1024,
        4,
        2 * 1024 * 1024,
        2 * 1024 * 1024,
        1024 * 1024,
        1024 * 1024,
        1_000,
        1024,
        1024,
    )
    .unwrap();
    let input = DockerPreparedSpecInput::new(
        "00000000-0000-4000-8000-000000000001",
        "00000000-0000-4000-8000-000000000002",
        digest('1'),
        digest('2'),
        digest('3'),
        7,
        "service-a",
        &snapshot,
        &snapshot,
        &control,
        true,
    )
    .unwrap()
    .with_resource_limits(limits)
    .unwrap();
    let invocation = build_docker_create_invocation(
        &profile(
            &std::env::current_exe().unwrap(),
            &root.path().join("identity.json"),
        ),
        &root.path().join("docker-config"),
        &input,
    )
    .unwrap();
    let argv = invocation.argv();
    for expected in [
        "--cpus=0.500",
        "--memory=67108864",
        "--memory-swap=67108864",
        "--pids-limit=4",
        "--tmpfs=/tmp:rw,noexec,nosuid,nodev,size=2097152,nr_inodes=4096",
        "--tmpfs=/scratch:rw,noexec,nosuid,nodev,size=1048576,nr_inodes=2048",
        "--tmpfs=/output:rw,noexec,nosuid,nodev,size=1048576,nr_inodes=1024",
    ] {
        assert!(argv.iter().any(|arg| arg == expected), "{expected}");
    }
    assert!(!argv.iter().any(|arg| arg == "--memory=536870912"));
}

#[test]
fn stopped_inspect_rejects_every_security_projection_widening() {
    let root = tempfile::tempdir().unwrap();
    let snapshot = root.path().join("snapshot").join("abc");
    let control = root.path().join("control");
    write_bundle_fixture(&snapshot);
    std::fs::create_dir(&control).unwrap();
    for name in ["hosts", "hostname", "resolv.conf"] {
        std::fs::write(control.join(name), b"").unwrap();
    }
    let input = DockerPreparedSpecInput::new(
        "00000000-0000-4000-8000-000000000001",
        "00000000-0000-4000-8000-000000000002",
        digest('1'),
        digest('2'),
        digest('3'),
        7,
        "service-a",
        &snapshot,
        &snapshot,
        &control,
        false,
    )
    .unwrap()
    .with_resource_limits(profile_limits())
    .unwrap();
    let profile = profile(
        &std::env::current_exe().unwrap(),
        &root.path().join("identity.json"),
    );
    let template = include_bytes!("fixtures/v0200-m2-docker-container-inspect-prepared.json");
    let mut value: serde_json::Value = serde_json::from_slice(template).unwrap();
    for mount in value["Mounts"].as_array_mut().unwrap() {
        let source = match mount["Destination"].as_str().unwrap() {
            "/workspace" => snapshot.clone(),
            "/.zen-bundle" => snapshot.clone(),
            "/etc/hosts" => control.join("hosts"),
            "/etc/hostname" => control.join("hostname"),
            _ => control.join("resolv.conf"),
        };
        mount["Source"] = serde_json::json!(docker_inspect_source(&source));
    }
    let expected_id = "e".repeat(64);
    verify_docker_prepared_inspect(
        &serde_json::to_vec(&value).unwrap(),
        &expected_id,
        &profile,
        &input,
    )
    .unwrap();

    type InspectMutation = (&'static str, Box<dyn Fn(&mut serde_json::Value)>);
    let mutations: Vec<InspectMutation> = vec![
        (
            "running",
            Box::new(|v| v["State"]["Running"] = serde_json::json!(true)),
        ),
        (
            "rootfs",
            Box::new(|v| v["HostConfig"]["ReadonlyRootfs"] = serde_json::json!(false)),
        ),
        (
            "image",
            Box::new(|v| v["Image"] = serde_json::json!(format!("sha256:{}", "9".repeat(64)))),
        ),
        (
            "entrypoint",
            Box::new(|v| v["Path"] = serde_json::json!("/bin/sh")),
        ),
        (
            "entrypoint config",
            Box::new(|v| v["Config"]["Entrypoint"] = serde_json::json!(["/bin/sh"])),
        ),
        (
            "cap drop",
            Box::new(|v| v["HostConfig"]["CapDrop"] = serde_json::json!([])),
        ),
        (
            "security opt",
            Box::new(|v| v["HostConfig"]["SecurityOpt"] = serde_json::json!([])),
        ),
        (
            "network",
            Box::new(|v| v["HostConfig"]["NetworkMode"] = serde_json::json!("bridge")),
        ),
        (
            "ipc",
            Box::new(|v| v["HostConfig"]["IpcMode"] = serde_json::json!("private")),
        ),
        (
            "swap",
            Box::new(|v| v["HostConfig"]["MemorySwap"] = serde_json::json!(-1)),
        ),
        (
            "user",
            Box::new(|v| v["Config"]["User"] = serde_json::json!("0:0")),
        ),
        (
            "env",
            Box::new(|v| v["Config"]["Env"] = serde_json::json!(["SECRET=x"])),
        ),
        (
            "rw mount",
            Box::new(|v| v["Mounts"][0]["RW"] = serde_json::json!(true)),
        ),
        (
            "snapshot source",
            Box::new(|v| v["Mounts"][0]["Source"] = serde_json::json!("C:/other")),
        ),
        (
            "missing control",
            Box::new(|v| {
                v["Mounts"].as_array_mut().unwrap().remove(1);
            }),
        ),
        (
            "rw control",
            Box::new(|v| v["Mounts"][1]["RW"] = serde_json::json!(true)),
        ),
        (
            "swapped control",
            Box::new(|v| {
                let source = v["Mounts"][1]["Source"].clone();
                v["Mounts"][1]["Source"] = v["Mounts"][2]["Source"].clone();
                v["Mounts"][2]["Source"] = source;
            }),
        ),
        (
            "dev shm",
            Box::new(|v| {
                v["Mounts"].as_array_mut().unwrap().push(serde_json::json!({
                    "Type":"tmpfs","Source":"","Destination":"/dev/shm","RW":true
                }));
            }),
        ),
        (
            "docker socket",
            Box::new(|v| {
                v["Mounts"].as_array_mut().unwrap().push(serde_json::json!({
                    "Type":"bind","Source":"/var/run/docker.sock","Destination":"/var/run/docker.sock","RW":false
                }));
            }),
        ),
        (
            "duplicate mount",
            Box::new(|v| {
                let duplicate = v["Mounts"][0].clone();
                v["Mounts"].as_array_mut().unwrap().push(duplicate);
            }),
        ),
        (
            "image volume",
            Box::new(|v| v["Config"]["Volumes"] = serde_json::json!({"/data":{}})),
        ),
        (
            "healthcheck",
            Box::new(|v| v["Config"]["Healthcheck"] = serde_json::json!({"Test":["CMD","x"]})),
        ),
        (
            "label",
            Box::new(|v| {
                v["Config"]["Labels"]["io.zen-agent.owner"] =
                    serde_json::json!(format!("sha256:{}", "9".repeat(64)))
            }),
        ),
        (
            "memory",
            Box::new(|v| v["HostConfig"]["Memory"] = serde_json::json!(536870913_i64)),
        ),
        (
            "pids",
            Box::new(|v| v["HostConfig"]["PidsLimit"] = serde_json::json!(4)),
        ),
        (
            "cpu",
            Box::new(|v| v["HostConfig"]["NanoCpus"] = serde_json::json!(999999999_i64)),
        ),
        (
            "tmpfs byte limit",
            Box::new(|v| {
                v["HostConfig"]["Tmpfs"]["/tmp"] =
                    serde_json::json!("rw,noexec,nosuid,nodev,nr_inodes=4096")
            }),
        ),
        (
            "tmpfs inode limit",
            Box::new(|v| {
                v["HostConfig"]["Tmpfs"]["/output"] =
                    serde_json::json!("rw,noexec,nosuid,nodev,size=4194304")
            }),
        ),
    ];
    for (name, mutate) in mutations {
        let mut changed = value.clone();
        mutate(&mut changed);
        assert_eq!(
            verify_docker_prepared_inspect(
                &serde_json::to_vec(&changed).unwrap(),
                &expected_id,
                &profile,
                &input
            )
            .unwrap_err()
            .code(),
            SandboxErrorCode::CapabilityMismatch,
            "{name}",
        );
    }
}

struct ScriptedPrepareControl {
    events: Mutex<Vec<String>>,
    inspect: Mutex<serde_json::Value>,
    fail_inspect: bool,
    create_outcome: ScriptedCreateOutcome,
    discovery: ScriptedDiscovery,
    fail_remove: bool,
    fail_absence_proof: bool,
    absent_after_remove: bool,
    removed: Mutex<Vec<String>>,
    container_id: String,
}

#[derive(Clone, Copy)]
enum ScriptedCreateOutcome {
    Success,
    NonZero,
    TransportError,
    MalformedStdout,
}

#[derive(Clone, Copy)]
enum ScriptedDiscovery {
    Empty,
    Owned,
    Foreign,
    Error,
}

impl ScriptedPrepareControl {
    fn new(snapshot: &std::path::Path, control: &std::path::Path, fail_inspect: bool) -> Self {
        let mut inspect: serde_json::Value = serde_json::from_slice(include_bytes!(
            "fixtures/v0200-m2-docker-container-inspect-prepared.json"
        ))
        .unwrap();
        for mount in inspect["Mounts"].as_array_mut().unwrap() {
            let source = match mount["Destination"].as_str().unwrap() {
                "/workspace" => snapshot.to_path_buf(),
                "/.zen-bundle" => snapshot.join("src"),
                "/etc/hosts" => control.join("hosts"),
                "/etc/hostname" => control.join("hostname"),
                _ => control.join("resolv.conf"),
            };
            mount["Source"] = serde_json::json!(docker_inspect_source(&source));
        }
        inspect["HostConfig"]["PidsLimit"] = serde_json::json!(32);
        Self {
            events: Mutex::new(Vec::new()),
            inspect: Mutex::new(inspect),
            fail_inspect,
            create_outcome: ScriptedCreateOutcome::Success,
            discovery: ScriptedDiscovery::Empty,
            fail_remove: false,
            fail_absence_proof: false,
            absent_after_remove: true,
            removed: Mutex::new(Vec::new()),
            container_id: "e".repeat(64),
        }
    }

    fn events(&self) -> Vec<String> {
        self.events.lock().unwrap().clone()
    }

    fn removed(&self) -> Vec<String> {
        self.removed.lock().unwrap().clone()
    }
}

#[async_trait]
impl DockerPrepareControl for ScriptedPrepareControl {
    async fn create(
        &self,
        invocation: DockerInvocation,
    ) -> Result<DockerCommandOutput, SandboxRuntimeError> {
        self.events.lock().unwrap().push("create".to_owned());
        if matches!(self.create_outcome, ScriptedCreateOutcome::TransportError) {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::BackendUnavailable,
            ));
        }
        if matches!(self.create_outcome, ScriptedCreateOutcome::NonZero) {
            return Ok(DockerCommandOutput {
                exit_code: 1,
                stdout: Vec::new(),
                stderr: b"image unavailable".to_vec(),
            });
        }
        let labels = invocation
            .argv()
            .iter()
            .filter_map(|arg| arg.strip_prefix("--label="))
            .map(|label| label.split_once('=').unwrap())
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .collect::<BTreeMap<_, _>>();
        self.inspect.lock().unwrap()["Config"]["Labels"] = serde_json::json!(labels);
        if let Some(arg) = invocation.argv().iter().find(|arg| {
            arg.starts_with("--mount=type=bind,source=")
                && arg.ends_with(",target=/output")
                && !arg.contains("readonly")
        }) {
            let source = arg
                .trim_start_matches("--mount=type=bind,source=")
                .trim_end_matches(",target=/output");
            let mut inspect = self.inspect.lock().unwrap();
            inspect["HostConfig"]["Tmpfs"]
                .as_object_mut()
                .unwrap()
                .remove("/output");
            inspect["Mounts"]
                .as_array_mut()
                .unwrap()
                .push(serde_json::json!({
                    "Type": "bind",
                    "Source": source,
                    "Destination": "/output",
                    "RW": true
                }));
        }
        if matches!(self.create_outcome, ScriptedCreateOutcome::MalformedStdout) {
            return Ok(DockerCommandOutput {
                exit_code: 0,
                stdout: b"../../not-a-container\n".to_vec(),
                stderr: Vec::new(),
            });
        }
        Ok(DockerCommandOutput {
            exit_code: 0,
            stdout: format!("{}\n", self.container_id).into_bytes(),
            stderr: Vec::new(),
        })
    }

    async fn inspect(
        &self,
        _container_id: &str,
    ) -> Result<DockerCommandOutput, SandboxRuntimeError> {
        self.events.lock().unwrap().push("inspect".to_owned());
        if self.fail_inspect {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::BackendUnavailable,
            ));
        }
        Ok(DockerCommandOutput {
            exit_code: 0,
            stdout: serde_json::to_vec(&*self.inspect.lock().unwrap()).unwrap(),
            stderr: Vec::new(),
        })
    }

    async fn discover_create(
        &self,
        identity: &zen_agent_adapters::DockerCreateRecoveryIdentity,
    ) -> Result<Vec<DockerReconcileObservation>, SandboxRuntimeError> {
        self.events.lock().unwrap().push("discover".to_owned());
        if matches!(self.discovery, ScriptedDiscovery::Error) {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::ReconcileFailed,
            ));
        }
        if matches!(self.discovery, ScriptedDiscovery::Empty) {
            return Ok(Vec::new());
        }
        let mut labels = identity.expected_labels().clone();
        if matches!(self.discovery, ScriptedDiscovery::Foreign) {
            labels.insert(
                "io.zen-agent.lease".to_owned(),
                "00000000-0000-4000-8000-000000000099".to_owned(),
            );
        }
        Ok(vec![DockerReconcileObservation::new(
            self.container_id.clone(),
            DockerArtifactState::Prepared,
            labels,
        )?])
    }

    async fn remove(&self, container_id: &str) -> Result<(), SandboxRuntimeError> {
        self.events.lock().unwrap().push("rm".to_owned());
        self.removed.lock().unwrap().push(container_id.to_owned());
        if self.fail_remove {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::TerminationFailed,
            ));
        }
        Ok(())
    }

    async fn verify_absent(&self, _container_id: &str) -> Result<bool, SandboxRuntimeError> {
        self.events.lock().unwrap().push("absent".to_owned());
        if self.fail_absence_proof {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::ReconcileFailed,
            ));
        }
        Ok(self.absent_after_remove)
    }
}

struct LifecycleAttached {
    frames: VecDeque<Result<Frame, DockerTransportError>>,
    barrier_released: Arc<AtomicBool>,
}

#[async_trait]
impl DockerAttachedProcess for LifecycleAttached {
    async fn write_frame(
        &mut self,
        frame: &Frame,
        _limits: ProtocolLimits,
    ) -> Result<(), DockerTransportError> {
        if matches!(frame, Frame::Terminate) {
            self.barrier_released.store(true, Ordering::SeqCst);
        }
        Ok(())
    }

    async fn read_frame(&mut self, _limits: ProtocolLimits) -> Result<Frame, DockerTransportError> {
        self.frames
            .pop_front()
            .unwrap_or(Err(DockerTransportError::ProtocolFailure))
    }

    async fn wait(&mut self) -> Result<i32, DockerTransportError> {
        Ok(0)
    }

    async fn kill(&mut self) -> Result<(), DockerTransportError> {
        Ok(())
    }
}

struct ScriptedLifecycleControl {
    events: Mutex<Vec<String>>,
    frames: Mutex<Option<VecDeque<Result<Frame, DockerTransportError>>>>,
    barrier_released: Arc<AtomicBool>,
}

struct FailedSessionActivationControl {
    events: Mutex<Vec<String>>,
    absent: AtomicBool,
}

#[async_trait]
impl DockerLifecycleControl for FailedSessionActivationControl {
    async fn revalidate(
        &self,
        _profile: &DockerSandboxProfileConfig,
        prepared: &DockerPreparedLease,
    ) -> Result<(), SandboxRuntimeError> {
        prepared.snapshot().revalidate()
    }

    async fn start(
        &self,
        _invocation: DockerInvocation,
    ) -> Result<Box<dyn DockerAttachedProcess>, SandboxRuntimeError> {
        Ok(Box::new(LifecycleAttached {
            frames: VecDeque::from([Ok(Frame::Ready {
                pid: 42,
                executable_identity:
                    "sha256:ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff"
                        .to_owned(),
            })]),
            barrier_released: Arc::new(AtomicBool::new(false)),
        }))
    }

    async fn remove(&self, _container_id: &str) -> Result<(), SandboxRuntimeError> {
        self.events.lock().unwrap().push("rm".to_owned());
        self.absent.store(true, Ordering::SeqCst);
        Ok(())
    }
}

#[async_trait]
impl DockerRecoveryControl for FailedSessionActivationControl {
    async fn observe(
        &self,
        _container_id: &str,
    ) -> Result<Option<DockerReconcileObservation>, SandboxRuntimeError> {
        unreachable!()
    }

    async fn remove(&self, _container_id: &str) -> Result<(), SandboxRuntimeError> {
        self.events.lock().unwrap().push("rm".to_owned());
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

struct AdmissionCountingTransport {
    calls: AtomicUsize,
}

#[async_trait]
impl DockerCliTransport for AdmissionCountingTransport {
    async fn output(
        &self,
        _invocation: DockerInvocation,
    ) -> Result<DockerCommandOutput, DockerTransportError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Err(DockerTransportError::SpawnFailed)
    }

    async fn spawn_attached(
        &self,
        _invocation: DockerInvocation,
    ) -> Result<Box<dyn DockerAttachedProcess>, DockerTransportError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Err(DockerTransportError::SpawnFailed)
    }
}

struct EmptyEnvironmentProvider {
    identity: SecurityDigest,
}

#[async_trait]
impl DockerActivationEnvironmentProvider for EmptyEnvironmentProvider {
    fn identity_digest(&self) -> &SecurityDigest {
        &self.identity
    }

    async fn resolve(
        &self,
        policy: &EnvironmentPolicy,
        _expected_identity: &SecurityDigest,
    ) -> Result<ResolvedActivationEnvironment, SandboxRuntimeError> {
        ResolvedActivationEnvironment::new(policy, BTreeMap::new(), BTreeMap::new(), 1024)
    }
}

struct CleanupControl {
    events: Mutex<Vec<String>>,
    absent: Mutex<bool>,
}

#[async_trait]
impl DockerRecoveryControl for CleanupControl {
    async fn observe(
        &self,
        _container_id: &str,
    ) -> Result<Option<DockerReconcileObservation>, SandboxRuntimeError> {
        unreachable!()
    }

    async fn remove(&self, _container_id: &str) -> Result<(), SandboxRuntimeError> {
        self.events.lock().unwrap().push("rm".to_owned());
        Ok(())
    }

    async fn verify_absent(&self, _container_id: &str) -> Result<bool, SandboxRuntimeError> {
        self.events.lock().unwrap().push("verify-absent".to_owned());
        Ok(*self.absent.lock().unwrap())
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

struct OutputControl {
    events: Mutex<Vec<String>>,
    tar: Mutex<Option<Vec<u8>>>,
    absent: Mutex<bool>,
    barrier_released: Option<Arc<AtomicBool>>,
}

#[async_trait]
impl DockerSuccessfulOutputControl for OutputControl {
    async fn remove(&self, _container_id: &str) -> Result<(), SandboxRuntimeError> {
        self.events.lock().unwrap().push("rm".to_owned());
        *self.absent.lock().unwrap() = true;
        Ok(())
    }

    async fn verify_absent(&self, _container_id: &str) -> Result<bool, SandboxRuntimeError> {
        self.events.lock().unwrap().push("verify-absent".to_owned());
        Ok(*self.absent.lock().unwrap())
    }

    async fn copy_output(&self, _container_id: &str) -> Result<Vec<u8>, SandboxRuntimeError> {
        self.events.lock().unwrap().push("copy-output".to_owned());
        if self
            .barrier_released
            .as_ref()
            .is_some_and(|released| released.load(Ordering::SeqCst))
        {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::TerminationFailed,
            ));
        }
        self.tar
            .lock()
            .unwrap()
            .take()
            .ok_or_else(|| SandboxRuntimeError::from_code(SandboxErrorCode::TerminationFailed))
    }
}

fn output_tar() -> Vec<u8> {
    let mut bytes = Vec::new();
    {
        let mut builder = tar::Builder::new(&mut bytes);
        let payload = b"candidate";
        let mut header = tar::Header::new_gnu();
        header.set_size(payload.len() as u64);
        header.set_mode(0o600);
        header.set_cksum();
        builder
            .append_data(&mut header, "result.txt", payload.as_slice())
            .unwrap();
        builder.finish().unwrap();
    }
    bytes
}

#[async_trait]
impl DockerLifecycleControl for ScriptedLifecycleControl {
    async fn revalidate(
        &self,
        _profile: &DockerSandboxProfileConfig,
        prepared: &DockerPreparedLease,
    ) -> Result<(), SandboxRuntimeError> {
        self.events.lock().unwrap().push("revalidate".to_owned());
        prepared.snapshot().revalidate()
    }

    async fn start(
        &self,
        _invocation: DockerInvocation,
    ) -> Result<Box<dyn DockerAttachedProcess>, SandboxRuntimeError> {
        self.events.lock().unwrap().push("start".to_owned());
        Ok(Box::new(LifecycleAttached {
            frames: self.frames.lock().unwrap().take().unwrap(),
            barrier_released: Arc::clone(&self.barrier_released),
        }))
    }

    async fn remove(&self, _container_id: &str) -> Result<(), SandboxRuntimeError> {
        self.events.lock().unwrap().push("rm".to_owned());
        Ok(())
    }
}

#[async_trait]
impl DockerRecoveryControl for ScriptedLifecycleControl {
    async fn observe(
        &self,
        _container_id: &str,
    ) -> Result<Option<DockerReconcileObservation>, SandboxRuntimeError> {
        unreachable!()
    }

    async fn remove(&self, _container_id: &str) -> Result<(), SandboxRuntimeError> {
        self.events.lock().unwrap().push("rm".to_owned());
        Ok(())
    }

    async fn verify_absent(&self, _container_id: &str) -> Result<bool, SandboxRuntimeError> {
        self.events.lock().unwrap().push("verify-absent".to_owned());
        Ok(true)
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

#[tokio::test]
async fn prepare_retains_only_a_stopped_container_and_emits_restorable_evidence() {
    let source = tempfile::tempdir().unwrap();
    std::fs::create_dir(source.path().join("src")).unwrap();
    std::fs::write(source.path().join("src").join("tool"), b"abc").unwrap();
    let service = tempfile::tempdir().unwrap();
    let store = DockerSnapshotStore::new(service_policy(service.path()), 16).unwrap();
    let attestation = prepared_attestation();
    let plan = prepared_plan(source.path(), &attestation);
    let approved = plan
        .approved_resource_bindings()
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    let sealed = store
        .seal_plan_bindings(
            plan.execution_id(),
            plan.authorization_root(),
            &approved,
            plan.resources().max_input_bytes(),
        )
        .unwrap();
    let control_root = sealed.control_mounts()[0]
        .host_path()
        .parent()
        .unwrap()
        .to_path_buf();
    let control = ScriptedPrepareControl::new(sealed.root(), &control_root, false);
    let request = prepare_request();
    let mut prepared = prepare_stopped_docker_container(
        &profile(
            &std::env::current_exe().unwrap(),
            &service.path().join("identity.json"),
        ),
        &service.path().join("docker-config"),
        BackendGeneration::new(7).unwrap(),
        "service-a",
        &plan,
        &attestation,
        request,
        sealed,
        &control,
    )
    .await
    .unwrap();
    let snapshot_root = prepared.snapshot().root().to_path_buf();
    let published_entry = snapshot_root.join("src").join("tool");
    let published_manifest = snapshot_root.join("src").join("manifest.json");

    assert_eq!(control.events(), ["create", "inspect"]);
    assert_eq!(prepared.lease().state(), SandboxLeaseState::Prepared);
    assert!(std::fs::metadata(&published_entry)
        .unwrap()
        .permissions()
        .readonly());
    assert!(std::fs::metadata(&published_manifest)
        .unwrap()
        .permissions()
        .readonly());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&snapshot_root)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o555
        );
        assert_eq!(
            std::fs::metadata(&published_entry)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o555
        );
        assert_eq!(
            std::fs::metadata(&published_manifest)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o444
        );
    }
    prepared.snapshot().revalidate().unwrap();
    let reconcile = ReconcileRequest::from_evidence(prepared.lease().prepared_evidence());
    let persisted = tempfile::tempdir().unwrap();
    let bytes_staging = persisted.path().join("prepared-record.json.tmp");
    let bytes_path = persisted.path().join("prepared-record.json");
    let digest_staging = persisted.path().join("prepared-record.digest.tmp");
    let digest_path = persisted.path().join("prepared-record.digest");
    std::fs::write(&bytes_staging, prepared.record().bytes()).unwrap();
    std::fs::rename(&bytes_staging, &bytes_path).unwrap();
    std::fs::write(
        &digest_staging,
        prepared.record().persistence_digest().as_str(),
    )
    .unwrap();
    std::fs::rename(&digest_staging, &digest_path).unwrap();
    let persisted_bytes = std::fs::read(bytes_path).unwrap();
    let persisted_digest =
        SecurityDigest::parse(std::fs::read_to_string(digest_path).unwrap()).unwrap();
    let restored = zen_agent_domain::PreparedSandboxEvidence::from_json_slice(
        &persisted_bytes,
        &persisted_digest,
        &plan,
        &attestation,
        &reconcile,
    )
    .unwrap();
    assert_eq!(restored, *prepared.lease().prepared_evidence());

    let wrong_digest = digest('f');
    assert!(zen_agent_domain::PreparedSandboxEvidence::from_json_slice(
        &persisted_bytes,
        &wrong_digest,
        &plan,
        &attestation,
        &reconcile,
    )
    .is_err());
    for field in [
        "owner_token",
        "artifact_identity",
        "backend_generation",
        "prepared_resources",
    ] {
        let mut value: serde_json::Value = serde_json::from_slice(&persisted_bytes).unwrap();
        match field {
            "owner_token" => value[field] = serde_json::json!("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
            "artifact_identity" => {
                value[field] = serde_json::json!(format!("docker-container:v1:{}", "a".repeat(64)))
            }
            "backend_generation" => value[field] = serde_json::json!(8),
            _ => value[field][0]["handle_token"] = serde_json::json!("replaced-snapshot-handle"),
        }
        assert!(
            zen_agent_domain::PreparedSandboxEvidence::from_json_slice(
                &serde_json::to_vec(&value).unwrap(),
                &persisted_digest,
                &plan,
                &attestation,
                &reconcile,
            )
            .is_err(),
            "{field}"
        );
    }

    let barrier_released = Arc::new(AtomicBool::new(false));
    let lifecycle = ScriptedLifecycleControl {
        events: Mutex::new(Vec::new()),
        frames: Mutex::new(Some(VecDeque::from([
            Ok(Frame::Ready {
                pid: 42,
                executable_identity: bytes_digest(&static_elf_fixture()).as_str().to_owned(),
            }),
            Ok(Frame::Stdout {
                exchange_id: None,
                payload: b"ok".to_vec(),
            }),
            Ok(Frame::Exit { code: 0 }),
        ]))),
        barrier_released: Arc::clone(&barrier_released),
    };
    let output = OutputControl {
        events: Mutex::new(Vec::new()),
        tar: Mutex::new(Some(output_tar())),
        absent: Mutex::new(false),
        barrier_released: Some(barrier_released),
    };
    let exec =
        SandboxExecRequest::new(vec!["/.zen-bundle/tool".to_owned()], Vec::new(), 65_536).unwrap();
    let mismatch = activate_prepared_docker_one_shot(
        &profile(
            &std::env::current_exe().unwrap(),
            &service.path().join("identity.json"),
        ),
        &service.path().join("docker-config"),
        &mut prepared,
        SandboxExecRequest::new(vec!["/.zen-bundle/other".to_owned()], Vec::new(), 65_536).unwrap(),
        BTreeMap::new(),
        &lifecycle,
        &output,
    )
    .await
    .unwrap_err();
    assert_eq!(mismatch.code(), SandboxErrorCode::ExecutionPlanStale);
    assert!(lifecycle.events.lock().unwrap().is_empty());
    let result = activate_prepared_docker_one_shot(
        &profile(
            &std::env::current_exe().unwrap(),
            &service.path().join("identity.json"),
        ),
        &service.path().join("docker-config"),
        &mut prepared,
        exec,
        BTreeMap::new(),
        &lifecycle,
        &output,
    )
    .await
    .unwrap();
    assert_eq!(result.stdout(), b"ok");
    assert_eq!(prepared.lease().state(), SandboxLeaseState::Running);
    assert_eq!(
        lifecycle.events.lock().unwrap().as_slice(),
        ["revalidate", "start"]
    );

    let replay = activate_prepared_docker_one_shot(
        &profile(
            &std::env::current_exe().unwrap(),
            &service.path().join("identity.json"),
        ),
        &service.path().join("docker-config"),
        &mut prepared,
        SandboxExecRequest::new(vec!["/.zen-bundle/tool".to_owned()], Vec::new(), 65_536).unwrap(),
        BTreeMap::new(),
        &lifecycle,
        &output,
    )
    .await
    .unwrap_err();
    assert_eq!(replay.code(), SandboxErrorCode::LeaseStateInvalid);
    assert_eq!(
        lifecycle
            .events
            .lock()
            .unwrap()
            .iter()
            .filter(|event| event.as_str() == "start")
            .count(),
        1
    );

    let cleanup = CleanupControl {
        events: Mutex::new(Vec::new()),
        absent: Mutex::new(false),
    };
    assert_eq!(
        terminate_prepared_docker_lease(&mut prepared, &cleanup)
            .await
            .unwrap_err()
            .code(),
        SandboxErrorCode::TerminationFailed
    );
    assert_eq!(prepared.lease().state(), SandboxLeaseState::Running);
    assert!(snapshot_root.exists());
    *cleanup.absent.lock().unwrap() = true;
    let snapshot_entry = snapshot_root.join("src").join("tool");
    let mut permissions = std::fs::metadata(&snapshot_entry).unwrap().permissions();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        permissions.set_mode(permissions.mode() | 0o200);
    }
    #[cfg(windows)]
    {
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
    }
    std::fs::set_permissions(&snapshot_entry, permissions).unwrap();
    std::fs::write(snapshot_entry, b"changed").unwrap();
    assert_eq!(
        terminate_prepared_docker_lease(&mut prepared, &cleanup)
            .await
            .unwrap_err()
            .code(),
        SandboxErrorCode::TerminationFailed
    );
    assert_eq!(prepared.lease().state(), SandboxLeaseState::Running);
    assert!(snapshot_root.exists());
    std::fs::write(snapshot_root.join("src").join("tool"), static_elf_fixture()).unwrap();
    assert_eq!(
        terminate_prepared_docker_lease(&mut prepared, &cleanup)
            .await
            .unwrap(),
        SandboxTermination::Terminated
    );
    assert_eq!(prepared.lease().state(), SandboxLeaseState::Terminated);
    assert!(!snapshot_root.exists());
    assert_eq!(
        *cleanup.events.lock().unwrap(),
        [
            "verify-absent",
            "rm",
            "verify-absent",
            "verify-absent",
            "verify-absent"
        ]
    );
    assert_eq!(
        terminate_prepared_docker_lease(&mut prepared, &cleanup)
            .await
            .unwrap(),
        SandboxTermination::AlreadyTerminated
    );
    assert_eq!(
        *cleanup.events.lock().unwrap(),
        [
            "verify-absent",
            "rm",
            "verify-absent",
            "verify-absent",
            "verify-absent"
        ]
    );
}

#[tokio::test]
async fn successful_one_shot_exports_output_before_remove_and_preserves_candidate() {
    let source = tempfile::tempdir().unwrap();
    std::fs::create_dir(source.path().join("src")).unwrap();
    std::fs::write(source.path().join("src").join("tool"), b"abc").unwrap();
    let service = tempfile::tempdir().unwrap();
    let profile = profile(
        &std::env::current_exe().unwrap(),
        &service.path().join("identity.json"),
    );
    let store = DockerSnapshotStore::new(service_policy(service.path()), 16).unwrap();
    let attestation = prepared_attestation();
    let plan = prepared_plan_with_requested_output(source.path(), &attestation);
    let approved = plan
        .approved_resource_bindings()
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    let sealed = store
        .seal_plan_bindings(
            plan.execution_id(),
            plan.authorization_root(),
            &approved,
            plan.resources().max_input_bytes(),
        )
        .unwrap();
    let control_root = sealed.control_mounts()[0]
        .host_path()
        .parent()
        .unwrap()
        .to_path_buf();
    let prepare_control = ScriptedPrepareControl::new(sealed.root(), &control_root, false);
    let mut prepared = prepare_stopped_docker_container(
        &profile,
        &service.path().join("docker-config"),
        BackendGeneration::new(7).unwrap(),
        "service-a",
        &plan,
        &attestation,
        prepare_request(),
        sealed,
        &prepare_control,
    )
    .await
    .unwrap();
    let snapshot_root = prepared.snapshot().root().to_path_buf();
    let barrier_released = Arc::new(AtomicBool::new(false));
    let lifecycle = ScriptedLifecycleControl {
        events: Mutex::new(Vec::new()),
        frames: Mutex::new(Some(VecDeque::from([
            Ok(Frame::Ready {
                pid: 42,
                executable_identity: bytes_digest(&static_elf_fixture()).as_str().to_owned(),
            }),
            Ok(Frame::Exit { code: 0 }),
        ]))),
        barrier_released: Arc::clone(&barrier_released),
    };
    let output = OutputControl {
        events: Mutex::new(Vec::new()),
        tar: Mutex::new(Some(output_tar())),
        absent: Mutex::new(false),
        barrier_released: Some(barrier_released),
    };
    activate_prepared_docker_one_shot(
        &profile,
        &service.path().join("docker-config"),
        &mut prepared,
        SandboxExecRequest::new(vec!["/.zen-bundle/tool".to_owned()], Vec::new(), 65_536).unwrap(),
        BTreeMap::new(),
        &lifecycle,
        &output,
    )
    .await
    .unwrap();
    let candidate = collect_successful_docker_lease(&mut prepared, &output)
        .await
        .unwrap();
    assert_eq!(
        *output.events.lock().unwrap(),
        ["copy-output", "verify-absent", "rm", "verify-absent"]
    );
    assert_eq!(
        std::fs::read(candidate.root().join("result.txt")).unwrap(),
        b"candidate"
    );
    assert!(candidate.revalidate().is_ok());
    assert!(!snapshot_root.exists());
    assert_eq!(prepared.lease().state(), SandboxLeaseState::Terminated);
}

#[tokio::test]
async fn prepared_process_session_starts_once_and_reuses_the_attached_stream() {
    let source = tempfile::tempdir().unwrap();
    std::fs::create_dir(source.path().join("src")).unwrap();
    std::fs::write(source.path().join("src").join("tool"), b"abc").unwrap();
    let service = tempfile::tempdir().unwrap();
    let store = DockerSnapshotStore::new(service_policy(service.path()), 16).unwrap();
    let attestation = prepared_attestation();
    let plan = prepared_plan_with_mode(
        source.path(),
        &attestation,
        "/workspace",
        ExecutionMode::ProcessSession,
    );
    let approved = plan
        .approved_resource_bindings()
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    let sealed = store
        .seal_plan_bindings(
            plan.execution_id(),
            plan.authorization_root(),
            &approved,
            plan.resources().max_input_bytes(),
        )
        .unwrap();
    let control_root = sealed.control_mounts()[0]
        .host_path()
        .parent()
        .unwrap()
        .to_path_buf();
    let prepare_control = ScriptedPrepareControl::new(sealed.root(), &control_root, false);
    let mut prepared = prepare_stopped_docker_container(
        &profile(
            &std::env::current_exe().unwrap(),
            &service.path().join("identity.json"),
        ),
        &service.path().join("docker-config"),
        BackendGeneration::new(7).unwrap(),
        "service-a",
        &plan,
        &attestation,
        prepare_request(),
        sealed,
        &prepare_control,
    )
    .await
    .unwrap();
    let lifecycle = ScriptedLifecycleControl {
        events: Mutex::new(Vec::new()),
        frames: Mutex::new(Some(VecDeque::from([
            Ok(Frame::Ready {
                pid: 42,
                executable_identity: bytes_digest(&static_elf_fixture()).as_str().to_owned(),
            }),
            Ok(Frame::Stdout {
                exchange_id: Some(1),
                payload: b"reply".to_vec(),
            }),
            Ok(Frame::ReplyEnd {
                exchange_id: 1,
                truncated: false,
            }),
        ]))),
        barrier_released: Arc::new(AtomicBool::new(false)),
    };
    let exec =
        SandboxExecRequest::new(vec!["/.zen-bundle/tool".to_owned()], Vec::new(), 65_536).unwrap();
    let mut session = activate_prepared_docker_process_session(
        &profile(
            &std::env::current_exe().unwrap(),
            &service.path().join("identity.json"),
        ),
        &service.path().join("docker-config"),
        &mut prepared,
        exec,
        BTreeMap::new(),
        &lifecycle,
    )
    .await
    .unwrap();
    let reply = session
        .exchange(BoundedStdioExchange::new(b"request".to_vec(), 100, 65_536).unwrap())
        .await
        .unwrap();
    assert_eq!(reply.payload(), b"reply");
    assert_eq!(prepared.lease().state(), SandboxLeaseState::Running);
    assert_eq!(
        lifecycle
            .events
            .lock()
            .unwrap()
            .iter()
            .filter(|event| event.as_str() == "start")
            .count(),
        1
    );
}

#[tokio::test]
async fn process_session_finalizer_cleans_a_failed_post_start_activation() {
    let source = tempfile::tempdir().unwrap();
    let service = tempfile::tempdir().unwrap();
    let store = DockerSnapshotStore::new(service_policy(service.path()), 16).unwrap();
    let attestation = prepared_attestation();
    let plan = prepared_plan_with_mode(
        source.path(),
        &attestation,
        "/workspace",
        ExecutionMode::ProcessSession,
    );
    let approved = plan
        .approved_resource_bindings()
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    let sealed = store
        .seal_plan_bindings(
            plan.execution_id(),
            plan.authorization_root(),
            &approved,
            plan.resources().max_input_bytes(),
        )
        .unwrap();
    let snapshot_root = sealed.root().to_path_buf();
    let control_root = sealed.control_mounts()[0]
        .host_path()
        .parent()
        .unwrap()
        .to_path_buf();
    let prepare_control = ScriptedPrepareControl::new(sealed.root(), &control_root, false);
    let mut prepared = prepare_stopped_docker_container(
        &profile(
            &std::env::current_exe().unwrap(),
            &service.path().join("identity.json"),
        ),
        &service.path().join("docker-config"),
        BackendGeneration::new(7).unwrap(),
        "service-a",
        &plan,
        &attestation,
        prepare_request(),
        sealed,
        &prepare_control,
    )
    .await
    .unwrap();
    let control = FailedSessionActivationControl {
        events: Mutex::new(Vec::new()),
        absent: AtomicBool::new(false),
    };

    let result = activate_prepared_docker_process_session(
        &profile(
            &std::env::current_exe().unwrap(),
            &service.path().join("identity.json"),
        ),
        &service.path().join("docker-config"),
        &mut prepared,
        SandboxExecRequest::new(vec!["/.zen-bundle/tool".to_owned()], Vec::new(), 65_536).unwrap(),
        BTreeMap::new(),
        &control,
    )
    .await;
    let error = match result {
        Ok(_) => panic!("mismatched Ready identity admitted"),
        Err(error) => error,
    };

    assert_eq!(error.code(), SandboxErrorCode::StartAmbiguous);
    assert_eq!(
        *control.events.lock().unwrap(),
        ["verify-absent", "rm", "verify-absent"]
    );
    assert_eq!(prepared.lease().state(), SandboxLeaseState::Terminated);
    assert!(!snapshot_root.exists());
}

#[tokio::test]
async fn prepare_failure_after_create_removes_the_container_once() {
    let source = tempfile::tempdir().unwrap();
    std::fs::create_dir(source.path().join("src")).unwrap();
    std::fs::write(source.path().join("src").join("tool"), b"abc").unwrap();
    let service = tempfile::tempdir().unwrap();
    let store = DockerSnapshotStore::new(service_policy(service.path()), 16).unwrap();
    let attestation = prepared_attestation();
    let plan = prepared_plan(source.path(), &attestation);
    let approved = plan
        .approved_resource_bindings()
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    let sealed = store
        .seal_plan_bindings(
            plan.execution_id(),
            plan.authorization_root(),
            &approved,
            plan.resources().max_input_bytes(),
        )
        .unwrap();
    let control_root = sealed.control_mounts()[0]
        .host_path()
        .parent()
        .unwrap()
        .to_path_buf();
    let snapshot_root = sealed.root().to_path_buf();
    let mut control = ScriptedPrepareControl::new(sealed.root(), &control_root, true);
    control.discovery = ScriptedDiscovery::Owned;
    let result = prepare_stopped_docker_container(
        &profile(
            &std::env::current_exe().unwrap(),
            &service.path().join("identity.json"),
        ),
        &service.path().join("docker-config"),
        BackendGeneration::new(7).unwrap(),
        "service-a",
        &plan,
        &attestation,
        prepare_request(),
        sealed,
        &control,
    )
    .await;
    assert!(result.is_err());
    assert_eq!(
        control.events(),
        ["create", "inspect", "discover", "rm", "absent"]
    );
    assert!(!snapshot_root.exists());
}

#[tokio::test]
async fn unavailable_runtime_rejects_prepare_before_any_docker_admission_side_effect() {
    let source = tempfile::tempdir().unwrap();
    std::fs::create_dir(source.path().join("src")).unwrap();
    std::fs::write(source.path().join("src").join("tool"), b"abc").unwrap();
    let service = tempfile::tempdir().unwrap();
    let service_root = service_policy(service.path());
    let identity_path = service.path().join("identity.json");
    std::fs::write(&identity_path, b"{}").unwrap();
    let attestation = prepared_attestation();
    let plan = prepared_plan(source.path(), &attestation);
    let transport = Arc::new(AdmissionCountingTransport {
        calls: AtomicUsize::new(0),
    });
    let runtime_profile = profile(&std::env::current_exe().unwrap(), &identity_path);
    let runtime = DockerSandboxRuntime::new(
        runtime_profile.clone(),
        service_root.clone(),
        BackendGeneration::new(7).unwrap(),
        Arc::clone(&transport),
        Arc::new(EmptyEnvironmentProvider {
            identity: digest('e'),
        }),
    )
    .unwrap();

    let error = match runtime.prepare_stopped(&plan, prepare_request()).await {
        Ok(_) => panic!("unavailable runtime admitted prepare"),
        Err(error) => error,
    };

    assert_eq!(error.code(), SandboxErrorCode::ReconcileFailed);
    assert_eq!(transport.calls.load(Ordering::SeqCst), 0);
    assert!(!service.path().join("docker-control-config").exists());

    let store = DockerSnapshotStore::new(service_root, 16).unwrap();
    let approved = plan
        .approved_resource_bindings()
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    let sealed = store
        .seal_plan_bindings(
            plan.execution_id(),
            plan.authorization_root(),
            &approved,
            plan.resources().max_input_bytes(),
        )
        .unwrap();
    let control_root = sealed.control_mounts()[0]
        .host_path()
        .parent()
        .unwrap()
        .to_path_buf();
    let prepare_control = ScriptedPrepareControl::new(sealed.root(), &control_root, false);
    let mut prepared = prepare_stopped_docker_container(
        &runtime_profile,
        &service.path().join("docker-config"),
        BackendGeneration::new(7).unwrap(),
        "service-a",
        &plan,
        &attestation,
        prepare_request(),
        sealed,
        &prepare_control,
    )
    .await
    .unwrap();
    let error = runtime
        .activate_prepared_one_shot(
            &mut prepared,
            SandboxExecRequest::new(vec!["/.zen-bundle/tool".to_owned()], Vec::new(), 65_536)
                .unwrap(),
        )
        .await
        .unwrap_err();
    assert_eq!(error.code(), SandboxErrorCode::ReconcileFailed);
    assert_eq!(transport.calls.load(Ordering::SeqCst), 0);

    for _ in 0..2 {
        let port_error = match SandboxRuntimePort::prepare(
            &runtime,
            prepared_plan(source.path(), &attestation),
            prepare_request(),
        )
        .await
        {
            Ok(_) => panic!("unavailable runtime port admitted prepare"),
            Err(error) => error,
        };
        assert_eq!(port_error.code(), SandboxErrorCode::ReconcileFailed);
    }
    assert_eq!(transport.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn prepare_rejects_a_fixed_pe_bundle_before_docker_create() {
    let source = tempfile::tempdir().unwrap();
    let service = tempfile::tempdir().unwrap();
    let store = DockerSnapshotStore::new(service_policy(service.path()), 16).unwrap();
    let attestation = prepared_attestation();
    let pe = fixed_pe_fixture();
    let plan = prepared_plan_with_payload(source.path(), &attestation, &pe);
    let approved = plan
        .approved_resource_bindings()
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    let sealed = store
        .seal_plan_bindings(
            plan.execution_id(),
            plan.authorization_root(),
            &approved,
            plan.resources().max_input_bytes(),
        )
        .unwrap();
    let snapshot_root = sealed.root().to_path_buf();
    let control_root = sealed.control_mounts()[0]
        .host_path()
        .parent()
        .unwrap()
        .to_path_buf();
    let control = ScriptedPrepareControl::new(sealed.root(), &control_root, false);

    let error = match prepare_stopped_docker_container(
        &profile(
            &std::env::current_exe().unwrap(),
            &service.path().join("identity.json"),
        ),
        &service.path().join("docker-config"),
        BackendGeneration::new(7).unwrap(),
        "service-a",
        &plan,
        &attestation,
        prepare_request(),
        sealed,
        &control,
    )
    .await
    {
        Ok(_) => panic!("fixed PE bundle reached Docker create"),
        Err(error) => error,
    };

    assert_eq!(error.code(), SandboxErrorCode::CapabilityMismatch);
    assert!(
        control.events().is_empty(),
        "Docker create must not be called"
    );
    assert!(!snapshot_root.exists());
}

#[tokio::test]
async fn prepare_discards_snapshot_when_verified_manifest_entry_does_not_match_plan() {
    let source = tempfile::tempdir().unwrap();
    let service = tempfile::tempdir().unwrap();
    let attestation = prepared_attestation();
    let mismatched_plan = prepared_plan_with_bundle_entry(source.path(), &attestation, "other");
    let store = DockerSnapshotStore::new(service_policy(service.path()), 16).unwrap();
    let approved = mismatched_plan
        .approved_resource_bindings()
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    let sealed = store
        .seal_plan_bindings(
            mismatched_plan.execution_id(),
            mismatched_plan.authorization_root(),
            &approved,
            mismatched_plan.resources().max_input_bytes(),
        )
        .unwrap();
    let snapshot_root = sealed.root().to_path_buf();
    let control_root = sealed.control_mounts()[0]
        .host_path()
        .parent()
        .unwrap()
        .to_path_buf();
    let control = ScriptedPrepareControl::new(sealed.root(), &control_root, false);

    let error = prepare_stopped_docker_container(
        &profile(
            &std::env::current_exe().unwrap(),
            &service.path().join("identity.json"),
        ),
        &service.path().join("docker-config"),
        BackendGeneration::new(7).unwrap(),
        "service-a",
        &mismatched_plan,
        &attestation,
        prepare_request(),
        sealed,
        &control,
    )
    .await
    .err()
    .unwrap();

    assert_eq!(error.code(), SandboxErrorCode::CapabilityMismatch);
    assert!(control.events().is_empty());
    assert!(!snapshot_root.exists());
}

#[tokio::test]
async fn prepare_discards_snapshot_when_generation_is_stale_before_create() {
    let source = tempfile::tempdir().unwrap();
    let service = tempfile::tempdir().unwrap();
    let attestation = prepared_attestation();
    let plan = prepared_plan(source.path(), &attestation);
    let store = DockerSnapshotStore::new(service_policy(service.path()), 16).unwrap();
    let approved = plan
        .approved_resource_bindings()
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    let sealed = store
        .seal_plan_bindings(
            plan.execution_id(),
            plan.authorization_root(),
            &approved,
            plan.resources().max_input_bytes(),
        )
        .unwrap();
    let snapshot_root = sealed.root().to_path_buf();
    let control_root = sealed.control_mounts()[0]
        .host_path()
        .parent()
        .unwrap()
        .to_path_buf();
    let control = ScriptedPrepareControl::new(sealed.root(), &control_root, false);

    let error = prepare_stopped_docker_container(
        &profile(
            &std::env::current_exe().unwrap(),
            &service.path().join("identity.json"),
        ),
        &service.path().join("docker-config"),
        BackendGeneration::new(8).unwrap(),
        "service-a",
        &plan,
        &attestation,
        prepare_request(),
        sealed,
        &control,
    )
    .await
    .err()
    .unwrap();

    assert_eq!(error.code(), SandboxErrorCode::ExecutionPlanStale);
    assert!(control.events().is_empty());
    assert!(!snapshot_root.exists());
}

#[tokio::test]
async fn prepare_rejects_mounts_that_the_workspace_projection_cannot_represent() {
    let source = tempfile::tempdir().unwrap();
    std::fs::create_dir(source.path().join("src")).unwrap();
    std::fs::write(source.path().join("src").join("tool"), b"abc").unwrap();
    let service = tempfile::tempdir().unwrap();
    let store = DockerSnapshotStore::new(service_policy(service.path()), 16).unwrap();
    let attestation = prepared_attestation();
    let plan = prepared_plan_with_mount_target(source.path(), &attestation, "/unexpected");
    let approved = plan
        .approved_resource_bindings()
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    let sealed = store
        .seal_plan_bindings(
            plan.execution_id(),
            plan.authorization_root(),
            &approved,
            plan.resources().max_input_bytes(),
        )
        .unwrap();
    let snapshot_root = sealed.root().to_path_buf();
    let control_root = sealed.control_mounts()[0]
        .host_path()
        .parent()
        .unwrap()
        .to_path_buf();
    let control = ScriptedPrepareControl::new(sealed.root(), &control_root, false);
    let error = prepare_stopped_docker_container(
        &profile(
            &std::env::current_exe().unwrap(),
            &service.path().join("identity.json"),
        ),
        &service.path().join("docker-config"),
        BackendGeneration::new(7).unwrap(),
        "service-a",
        &plan,
        &attestation,
        prepare_request(),
        sealed,
        &control,
    )
    .await
    .err()
    .unwrap();
    assert_eq!(error.code(), SandboxErrorCode::CapabilityMismatch);
    assert!(control.events().is_empty());
    assert!(!snapshot_root.exists());
}

struct FailedPrepareObservation {
    code: SandboxErrorCode,
    snapshot_exists: bool,
    events: Vec<String>,
    removed: Vec<String>,
}

async fn run_failed_create(
    create_outcome: ScriptedCreateOutcome,
    discovery: ScriptedDiscovery,
    fail_remove: bool,
    fail_absence_proof: bool,
    absent_after_remove: bool,
) -> FailedPrepareObservation {
    let source = tempfile::tempdir().unwrap();
    std::fs::create_dir(source.path().join("src")).unwrap();
    std::fs::write(source.path().join("src").join("tool"), b"abc").unwrap();
    let service = tempfile::tempdir().unwrap();
    let store = DockerSnapshotStore::new(service_policy(service.path()), 16).unwrap();
    let attestation = prepared_attestation();
    let plan = prepared_plan(source.path(), &attestation);
    let approved = plan
        .approved_resource_bindings()
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    let sealed = store
        .seal_plan_bindings(
            plan.execution_id(),
            plan.authorization_root(),
            &approved,
            plan.resources().max_input_bytes(),
        )
        .unwrap();
    let snapshot_root = sealed.root().to_path_buf();
    let control_root = sealed.control_mounts()[0]
        .host_path()
        .parent()
        .unwrap()
        .to_path_buf();
    let mut control = ScriptedPrepareControl::new(sealed.root(), &control_root, false);
    control.create_outcome = create_outcome;
    control.discovery = discovery;
    control.fail_remove = fail_remove;
    control.fail_absence_proof = fail_absence_proof;
    control.absent_after_remove = absent_after_remove;
    let error = prepare_stopped_docker_container(
        &profile(
            &std::env::current_exe().unwrap(),
            &service.path().join("identity.json"),
        ),
        &service.path().join("docker-config"),
        BackendGeneration::new(7).unwrap(),
        "service-a",
        &plan,
        &attestation,
        prepare_request(),
        sealed,
        &control,
    )
    .await
    .err()
    .unwrap();
    FailedPrepareObservation {
        code: error.code(),
        snapshot_exists: snapshot_root.exists(),
        events: control.events(),
        removed: control.removed(),
    }
}

#[tokio::test]
async fn image_removal_race_proves_absence_before_discarding_the_snapshot() {
    let observed = run_failed_create(
        ScriptedCreateOutcome::NonZero,
        ScriptedDiscovery::Empty,
        false,
        false,
        true,
    )
    .await;
    assert_eq!(observed.code, SandboxErrorCode::ImageUnavailable);
    assert_eq!(observed.events, ["create", "discover"]);
    assert!(observed.removed.is_empty());
    assert!(!observed.snapshot_exists);
}

#[tokio::test]
async fn ambiguous_create_malformed_stdout_removes_owned_artifact_and_proves_absence() {
    let observed = run_failed_create(
        ScriptedCreateOutcome::MalformedStdout,
        ScriptedDiscovery::Owned,
        false,
        false,
        true,
    )
    .await;
    assert_eq!(observed.code, SandboxErrorCode::BackendUnavailable);
    assert_eq!(observed.events, ["create", "discover", "rm", "absent"]);
    assert_eq!(observed.removed, ["e".repeat(64)]);
    assert!(!observed.snapshot_exists);
}

#[tokio::test]
async fn ambiguous_create_transport_error_recovers_daemon_side_artifact() {
    let observed = run_failed_create(
        ScriptedCreateOutcome::TransportError,
        ScriptedDiscovery::Owned,
        false,
        false,
        true,
    )
    .await;
    assert_eq!(observed.code, SandboxErrorCode::BackendUnavailable);
    assert_eq!(observed.events, ["create", "discover", "rm", "absent"]);
    assert_eq!(observed.removed, ["e".repeat(64)]);
    assert!(!observed.snapshot_exists);
}

#[tokio::test]
async fn ambiguous_create_preserves_same_name_foreign_artifact_and_snapshot() {
    let observed = run_failed_create(
        ScriptedCreateOutcome::MalformedStdout,
        ScriptedDiscovery::Foreign,
        false,
        false,
        true,
    )
    .await;
    assert_eq!(observed.code, SandboxErrorCode::TerminationFailed);
    assert_eq!(observed.events, ["create", "discover"]);
    assert!(observed.removed.is_empty());
    assert!(observed.snapshot_exists);
}

#[tokio::test]
async fn ambiguous_create_cleanup_uncertainty_retains_snapshot() {
    for (discovery, fail_remove, fail_absence_proof, absent_after_remove) in [
        (ScriptedDiscovery::Error, false, false, true),
        (ScriptedDiscovery::Owned, true, false, true),
        (ScriptedDiscovery::Owned, false, true, true),
        (ScriptedDiscovery::Owned, false, false, false),
    ] {
        let observed = run_failed_create(
            ScriptedCreateOutcome::MalformedStdout,
            discovery,
            fail_remove,
            fail_absence_proof,
            absent_after_remove,
        )
        .await;
        assert_eq!(observed.code, SandboxErrorCode::TerminationFailed);
        assert!(observed.snapshot_exists);
    }
}

fn prepared_attestation() -> SandboxAttestation {
    SandboxAttestation::new(
        zen_agent_domain::BackendKind::Docker,
        "docker-27.3.1".to_owned(),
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
        ]),
        Some(digest('a')),
        BackendGeneration::new(7).unwrap(),
        Vec::new(),
    )
    .unwrap()
}

fn prepared_plan(root: &std::path::Path, attestation: &SandboxAttestation) -> SandboxExecutionPlan {
    prepared_plan_with_mode(root, attestation, "/workspace", ExecutionMode::OneShot)
}

fn prepared_plan_with_requested_output(
    root: &std::path::Path,
    attestation: &SandboxAttestation,
) -> SandboxExecutionPlan {
    std::fs::create_dir_all(root.join("output")).unwrap();
    let limits = profile_limits();
    prepared_plan_with_mode_payload_entry_and_mounts(
        root,
        attestation,
        "/workspace",
        ExecutionMode::OneShot,
        &static_elf_fixture(),
        "tool",
        vec![MountRule::new(
            snapshot_binding(&root.join("output"), directory_digest(&root.join("output"))),
            "/output",
            MountAccess::ReadWrite,
            Some(limits.output_root_bytes()),
            Some(64),
        )
        .unwrap()],
    )
}

fn prepared_plan_with_mount_target(
    root: &std::path::Path,
    attestation: &SandboxAttestation,
    mount_target: &str,
) -> SandboxExecutionPlan {
    prepared_plan_with_mode(root, attestation, mount_target, ExecutionMode::OneShot)
}

fn prepared_plan_with_mode(
    root: &std::path::Path,
    attestation: &SandboxAttestation,
    mount_target: &str,
    mode: ExecutionMode,
) -> SandboxExecutionPlan {
    prepared_plan_with_mode_and_payload(
        root,
        attestation,
        mount_target,
        mode,
        &static_elf_fixture(),
    )
}

fn prepared_plan_with_payload(
    root: &std::path::Path,
    attestation: &SandboxAttestation,
    payload: &[u8],
) -> SandboxExecutionPlan {
    prepared_plan_with_mode_and_payload(
        root,
        attestation,
        "/workspace",
        ExecutionMode::OneShot,
        payload,
    )
}

fn prepared_plan_with_bundle_entry(
    root: &std::path::Path,
    attestation: &SandboxAttestation,
    manifest_entry: &str,
) -> SandboxExecutionPlan {
    prepared_plan_with_mode_payload_and_entry(
        root,
        attestation,
        "/workspace",
        ExecutionMode::OneShot,
        &static_elf_fixture(),
        manifest_entry,
    )
}

fn prepared_plan_with_mode_and_payload(
    root: &std::path::Path,
    attestation: &SandboxAttestation,
    mount_target: &str,
    mode: ExecutionMode,
    payload: &[u8],
) -> SandboxExecutionPlan {
    prepared_plan_with_mode_payload_and_entry(
        root,
        attestation,
        mount_target,
        mode,
        payload,
        "tool",
    )
}

fn prepared_plan_with_mode_payload_and_entry(
    root: &std::path::Path,
    attestation: &SandboxAttestation,
    mount_target: &str,
    mode: ExecutionMode,
    payload: &[u8],
    manifest_entry: &str,
) -> SandboxExecutionPlan {
    prepared_plan_with_mode_payload_entry_and_mounts(
        root,
        attestation,
        mount_target,
        mode,
        payload,
        manifest_entry,
        Vec::new(),
    )
}

fn prepared_plan_with_mode_payload_entry_and_mounts(
    root: &std::path::Path,
    attestation: &SandboxAttestation,
    mount_target: &str,
    mode: ExecutionMode,
    payload: &[u8],
    manifest_entry: &str,
    extra_mounts: Vec<MountRule>,
) -> SandboxExecutionPlan {
    write_bundle_fixture_with_entry(&root.join("src"), manifest_entry, payload);
    let root_binding = snapshot_binding(root, directory_digest(root));
    let source_binding = snapshot_binding(&root.join("src"), directory_digest(&root.join("src")));
    let executable_binding =
        snapshot_binding(&root.join("src").join("tool"), bytes_digest(payload));
    let mut mounts = vec![MountRule::new(
        root_binding.clone(),
        mount_target,
        MountAccess::ReadOnly,
        None,
        None,
    )
    .unwrap()];
    mounts.extend(extra_mounts);
    SandboxExecutionPlan::new(SandboxExecutionPlanInput {
        execution_id: ExecutionIdentity::parse("00000000-0000-4000-8000-000000000001").unwrap(),
        schema_revision: 1,
        policy_revision: "policy-v1".to_owned(),
        workspace_id: "workspace-1".to_owned(),
        session_id: "session-1".to_owned(),
        task_id: "task-1".to_owned(),
        origin: ExecutionOrigin::LocalInteractive,
        tool_name: "native.shell.run".to_owned(),
        tool_descriptor_digest: digest('1'),
        backend: zen_agent_domain::BackendKind::Docker,
        backend_version: "docker-27.3.1".to_owned(),
        backend_attestation_digest: attestation.attestation_digest().clone(),
        authorization_root: root_binding,
        working_directory: source_binding,
        executable: executable_binding,
        inputs: Vec::new(),
        request_identity: SandboxRequestIdentity::from_normalized(
            &["/.zen-bundle/tool"],
            bytes_digest(&[]),
            0,
        )
        .unwrap(),
        mounts,
        network: NetworkMode::None,
        environment: EnvironmentPolicy::empty(),
        environment_values: BTreeMap::new(),
        resources: profile_limits(),
        process: ProcessPolicy {
            operation: ProcessOperationKind::OpaqueShell,
            mode,
            allow_children: true,
            kill_process_tree: true,
        },
        process_session_ttl_seconds: (mode == ExecutionMode::ProcessSession).then_some(60),
        normalized_action_digest: digest('2'),
        risk: RiskAssessment::new([RiskClass::ProcessExecute], ["sandbox.process"]).unwrap(),
        approval_mode: ApprovalMode::ApproveOnce,
        legal_approval_scopes: [ApprovalScope::Once].into_iter().collect(),
        required_controls: attestation.supported_controls().clone(),
    })
    .unwrap()
}

fn prepare_request() -> SandboxPrepareRequest {
    SandboxPrepareRequest::new(
        SandboxLeaseId::parse("00000000-0000-4000-8000-000000000002").unwrap(),
        LeaseNonce::parse("0123456789abcdef0123456789abcdef").unwrap(),
        LeaseOwnerToken::parse("fedcba9876543210fedcba9876543210").unwrap(),
    )
}

fn snapshot_binding(path: &std::path::Path, digest: SecurityDigest) -> ResourceBinding {
    ResourceBinding::new(
        path.to_string_lossy().replace('\\', "/"),
        ResourceIdentity::snapshot(digest).unwrap(),
    )
    .unwrap()
}

fn docker_inspect_source(path: &std::path::Path) -> String {
    let path = path.to_string_lossy();
    path.strip_prefix(r"\\?\").unwrap_or(&path).to_owned()
}

fn directory_digest(path: &std::path::Path) -> SecurityDigest {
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

fn directory_records(
    root: &std::path::Path,
    directory: &std::path::Path,
) -> Vec<(u8, String, Vec<u8>)> {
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
