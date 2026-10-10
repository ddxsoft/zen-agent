use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use zen_agent_core::DockerSandboxProfileConfig;
use zen_agent_domain::{CapabilitySet, SandboxControl, SandboxErrorCode, SandboxRuntimeError};

use super::spec::{docker_bind_source, DockerPreparedSpecInput, INIT_PATH};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PreparedWire {
    #[serde(rename = "Id")]
    id: String,
    #[serde(rename = "State")]
    state: StateWire,
    #[serde(rename = "Image")]
    image: String,
    #[serde(rename = "Path")]
    path: String,
    #[serde(rename = "Args")]
    args: Vec<String>,
    #[serde(rename = "Config")]
    config: ConfigWire,
    #[serde(rename = "HostConfig")]
    host: HostWire,
    #[serde(rename = "Mounts")]
    mounts: Vec<MountWire>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StateWire {
    #[serde(rename = "Running")]
    running: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfigWire {
    #[serde(rename = "User")]
    user: String,
    #[serde(rename = "Env")]
    environment: Vec<String>,
    #[serde(rename = "Entrypoint")]
    entrypoint: Vec<String>,
    #[serde(rename = "Healthcheck")]
    healthcheck: Option<serde_json::Value>,
    #[serde(rename = "Volumes")]
    volumes: Option<serde_json::Value>,
    #[serde(rename = "Labels")]
    labels: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HostWire {
    #[serde(rename = "ReadonlyRootfs")]
    read_only_root: bool,
    #[serde(rename = "NetworkMode")]
    network: String,
    #[serde(rename = "IpcMode")]
    ipc: String,
    #[serde(rename = "PidsLimit")]
    pids: i64,
    #[serde(rename = "Memory")]
    memory: i64,
    #[serde(rename = "MemorySwap")]
    memory_swap: i64,
    #[serde(rename = "NanoCpus")]
    nano_cpus: i64,
    #[serde(rename = "CapDrop")]
    cap_drop: Vec<String>,
    #[serde(rename = "SecurityOpt")]
    security_opt: Vec<String>,
    #[serde(rename = "Tmpfs")]
    tmpfs: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MountWire {
    #[serde(rename = "Type")]
    kind: String,
    #[serde(rename = "Source")]
    source: String,
    #[serde(rename = "Destination")]
    destination: String,
    #[serde(rename = "RW")]
    read_write: bool,
}

pub fn verify_docker_prepared_inspect(
    bytes: &[u8],
    expected_id: &str,
    profile: &DockerSandboxProfileConfig,
    input: &DockerPreparedSpecInput,
) -> Result<CapabilitySet, SandboxRuntimeError> {
    if bytes.is_empty() || bytes.len() > 1024 * 1024 {
        return Err(capability_mismatch());
    }
    let wire: PreparedWire = serde_json::from_slice(bytes).map_err(|_| capability_mismatch())?;
    let limits = input.resource_limits().ok_or_else(capability_mismatch)?;
    let expected_pids = if input.allow_children() {
        i64::from(limits.pids())
    } else {
        i64::from(super::spec::CLOSED_PROCESS_PIDS_LIMIT)
    };
    let mut expected_tmpfs = BTreeMap::from([
        (
            "/tmp".to_owned(),
            format!(
                "rw,noexec,nosuid,nodev,size={},nr_inodes={}",
                limits.tmpfs_bytes(),
                profile.inode_limits.tmpfs
            ),
        ),
        (
            "/scratch".to_owned(),
            format!(
                "rw,noexec,nosuid,nodev,size={},nr_inodes={}",
                limits.scratch_bytes(),
                profile.inode_limits.scratch
            ),
        ),
    ]);
    let mut expected_mounts = BTreeMap::from([
        (
            "/workspace".to_owned(),
            docker_bind_source(input.workspace_root()).map_err(|_| capability_mismatch())?,
        ),
        (
            "/.zen-bundle".to_owned(),
            docker_bind_source(input.bundle_root()).map_err(|_| capability_mismatch())?,
        ),
        (
            "/etc/hosts".to_owned(),
            docker_bind_source(&input.control_root().join("hosts"))
                .map_err(|_| capability_mismatch())?,
        ),
        (
            "/etc/hostname".to_owned(),
            docker_bind_source(&input.control_root().join("hostname"))
                .map_err(|_| capability_mismatch())?,
        ),
        (
            "/etc/resolv.conf".to_owned(),
            docker_bind_source(&input.control_root().join("resolv.conf"))
                .map_err(|_| capability_mismatch())?,
        ),
    ]);
    if let Some(output) = input.output_bind() {
        expected_mounts.insert(
            "/output".to_owned(),
            docker_bind_source(output).map_err(|_| capability_mismatch())?,
        );
    } else {
        expected_tmpfs.insert(
            "/output".to_owned(),
            format!(
                "rw,noexec,nosuid,nodev,size={},nr_inodes={}",
                limits.output_root_bytes(),
                profile.inode_limits.output
            ),
        );
    }
    let mut mounts = BTreeMap::new();
    let mut output_writable = false;
    for mount in wire.mounts {
        if mount.kind != "bind" {
            return Err(capability_mismatch());
        }
        if mount.destination == "/output" {
            if !mount.read_write || output_writable {
                return Err(capability_mismatch());
            }
            output_writable = true;
        } else if mount.read_write {
            return Err(capability_mismatch());
        }
        if mounts.insert(mount.destination, mount.source).is_some() {
            return Err(capability_mismatch());
        }
    }
    if input.output_bind().is_some() != output_writable
        || wire.id != expected_id
        || wire.state.running
        || wire.image != profile.image_identity.config_digest
        || wire.path != INIT_PATH
        || wire.args != ["--protocol", "v1"]
        || wire.config.user
            != format!(
                "{}:{}",
                profile.container_identity.uid, profile.container_identity.gid
            )
        || wire.config.environment != ["PATH="]
        || wire.config.entrypoint != [INIT_PATH]
        || !healthcheck_is_disabled(wire.config.healthcheck.as_ref())
        || wire.config.volumes.is_some()
        || wire.config.labels != input.labels()
        || !wire.host.read_only_root
        || wire.host.network != "none"
        || wire.host.ipc != "none"
        || wire.host.pids != expected_pids
        || wire.host.memory
            != i64::try_from(limits.memory_bytes()).map_err(|_| capability_mismatch())?
        || wire.host.memory_swap
            != i64::try_from(limits.memory_bytes()).map_err(|_| capability_mismatch())?
        || wire.host.nano_cpus != i64::from(limits.cpu_millis()) * 1_000_000
        || wire.host.cap_drop != ["ALL"]
        || wire.host.security_opt != ["no-new-privileges"]
        || wire.host.tmpfs != expected_tmpfs
        || mounts != expected_mounts
        || mounts
            .keys()
            .any(|target| target == "/dev/shm" || target.contains("docker.sock"))
    {
        return Err(capability_mismatch());
    }
    Ok(CapabilitySet::new(BTreeSet::from([
        SandboxControl::ReadOnlyRoot,
        SandboxControl::FilesystemPolicy,
        SandboxControl::NetworkIsolation,
        SandboxControl::ProcessTreeContainment,
        SandboxControl::CpuLimit,
        SandboxControl::MemoryLimit,
        SandboxControl::PidsLimit,
        SandboxControl::DiskLimit,
        SandboxControl::WritableLayerLimit,
        SandboxControl::ScratchLimit,
        SandboxControl::ResourceIdentity,
        SandboxControl::NoNewPrivileges,
        SandboxControl::RestrictedIdentity,
        SandboxControl::RunAsNonRoot,
    ])))
}

fn healthcheck_is_disabled(value: Option<&serde_json::Value>) -> bool {
    match value {
        None | Some(serde_json::Value::Null) => true,
        Some(value) => value.as_object().is_some_and(|object| {
            object.len() == 1
                && object
                    .get("Test")
                    .and_then(serde_json::Value::as_array)
                    .is_some_and(|test| test.len() == 1 && test[0].as_str() == Some("NONE"))
        }),
    }
}

fn capability_mismatch() -> SandboxRuntimeError {
    SandboxRuntimeError::from_code(SandboxErrorCode::CapabilityMismatch)
}
