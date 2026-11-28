use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::io::AsyncReadExt;
use zen_agent_core::{DockerControlProfileConfig, DockerSandboxProfileConfig};
use zen_agent_domain::{
    BackendFinding, BackendGeneration, CapabilitySet, SandboxAttestation, SandboxControl,
    SandboxErrorCode, SandboxRuntimeError, SecurityDigest,
};

use super::{
    open_regular_file_no_follow, parse_docker_discovery_ids, parse_docker_reconcile_observation,
    DockerAttachedProcess, DockerCliTransport, DockerCommandOutput, DockerInvocation,
    DockerLifecycleControl, DockerPrepareControl, DockerPreparedLease, DockerReconcileObservation,
    DockerRecoveryControl, DockerServiceRootPolicy, DockerSuccessfulOutputControl,
    DockerTransportError,
};

const HOSTILE_ENVIRONMENT: &[&str] = &[
    "DOCKER_HOST",
    "DOCKER_CONTEXT",
    "DOCKER_CONFIG",
    "DOCKER_CERT_PATH",
    "DOCKER_TLS_VERIFY",
    "DOCKER_API_VERSION",
    "DOCKER_CLI_PLUGIN_EXTRA_DIRS",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "DOCKER_AUTH_CONFIG",
    "DOCKER_CONTENT_TRUST",
    "DOCKER_CONTENT_TRUST_SERVER",
    "DOCKER_CUSTOM_HEADERS",
    "DOCKER_DEFAULT_PLATFORM",
    "http_proxy",
    "https_proxy",
    "all_proxy",
    "no_proxy",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DockerOperation {
    Version,
    Info,
    ImageInspect,
    CanaryCreate(super::DockerCreateRecoveryIdentity),
    ContainerInspect(String),
    PreparedContainerInspect(String),
    ReconcileContainerInspect(String),
    DiscoverCreate(super::DockerCreateRecoveryIdentity),
    DiscoverOwned(String),
    CopyOutput(String),
    Remove(String),
}

pub fn docker_container_is_absent(output: &DockerCommandOutput, container_id: &str) -> bool {
    if output.exit_code != 1
        || !matches!(output.stdout.as_slice(), b"" | b"\n" | b"\r\n")
        || output.stderr.len() > 256
        || validate_container_id(container_id).is_err()
    {
        return false;
    }
    let daemon = format!("Error response from daemon: No such container: {container_id}");
    let cli = format!("Error: No such container: {container_id}");
    [daemon, cli].iter().any(|expected| {
        output.stderr == format!("{expected}\n").as_bytes()
            || output.stderr == format!("{expected}\r\n").as_bytes()
    })
}

pub fn reject_hostile_docker_environment(
    parent: &BTreeMap<String, String>,
) -> Result<(), DockerTransportError> {
    if HOSTILE_ENVIRONMENT
        .iter()
        .any(|name| parent.contains_key(*name))
    {
        Err(DockerTransportError::HostileEnvironment)
    } else {
        Ok(())
    }
}

pub fn build_docker_invocation(
    config: &DockerSandboxProfileConfig,
    control_dir: &Path,
    operation: DockerOperation,
) -> Result<DockerInvocation, DockerTransportError> {
    if !control_dir.is_absolute() {
        return Err(DockerTransportError::InvalidInvocation);
    }
    let mut argv = vec![
        "--host".to_owned(),
        config.control.endpoint.clone(),
        "--config".to_owned(),
        control_dir.to_string_lossy().into_owned(),
    ];
    let max_output_bytes = match &operation {
        DockerOperation::CopyOutput(_) => usize::try_from(
            config
                .output_mb
                .checked_mul(1024 * 1024)
                .ok_or(DockerTransportError::InvalidInvocation)?,
        )
        .map_err(|_| DockerTransportError::InvalidInvocation)?,
        _ => 1024 * 1024,
    };
    match operation {
        DockerOperation::Version => argv.extend([
            "version".to_owned(),
            "--format".to_owned(),
            VERSION_FORMAT.to_owned(),
        ]),
        DockerOperation::Info => argv.extend([
            "info".to_owned(),
            "--format".to_owned(),
            INFO_FORMAT.to_owned(),
        ]),
        DockerOperation::ImageInspect => argv.extend([
            "image".to_owned(),
            "inspect".to_owned(),
            "--format".to_owned(),
            IMAGE_INSPECT_FORMAT.to_owned(),
            config.image.clone(),
        ]),
        DockerOperation::CanaryCreate(identity) => {
            argv.extend([
                "create".to_owned(),
                "--pull=never".to_owned(),
                "--no-healthcheck".to_owned(),
                "--ipc=none".to_owned(),
                "--network=none".to_owned(),
                "--read-only".to_owned(),
                "--cap-drop=ALL".to_owned(),
                "--security-opt=no-new-privileges=true".to_owned(),
                format!("--pids-limit={}", config.pids_limit),
                format!("--memory={}m", config.memory_mb),
                format!("--memory-swap={}m", config.memory_mb),
                format!("--cpus={:.3}", f64::from(config.cpu_millis) / 1000.0),
                format!(
                    "--user={}:{}",
                    config.container_identity.uid, config.container_identity.gid
                ),
                format!(
                    "--tmpfs=/tmp:rw,noexec,nosuid,nodev,size={}m,nr_inodes={}",
                    config.tmpfs_mb, config.inode_limits.tmpfs
                ),
                format!(
                    "--tmpfs=/scratch:rw,noexec,nosuid,nodev,size={}m,nr_inodes={}",
                    config.scratch_mb, config.inode_limits.scratch
                ),
                format!(
                    "--tmpfs=/output:rw,noexec,nosuid,nodev,size={}m,nr_inodes={}",
                    config.output_mb, config.inode_limits.output
                ),
                format!("--name={}", identity.name()),
            ]);
            for (name, value) in identity.expected_labels() {
                argv.push(format!("--label={name}={value}"));
            }
            argv.push(config.image.clone());
        }
        DockerOperation::ContainerInspect(id) => {
            validate_container_id(&id)?;
            argv.extend([
                "container".to_owned(),
                "inspect".to_owned(),
                "--format".to_owned(),
                CANARY_INSPECT_FORMAT.to_owned(),
                id,
            ]);
        }
        DockerOperation::PreparedContainerInspect(id) => {
            validate_container_id(&id)?;
            argv.extend([
                "container".to_owned(),
                "inspect".to_owned(),
                "--format".to_owned(),
                PREPARED_INSPECT_FORMAT.to_owned(),
                id,
            ]);
        }
        DockerOperation::ReconcileContainerInspect(id) => {
            validate_container_id(&id)?;
            argv.extend([
                "container".to_owned(),
                "inspect".to_owned(),
                "--format".to_owned(),
                RECONCILE_INSPECT_FORMAT.to_owned(),
                id,
            ]);
        }
        DockerOperation::DiscoverCreate(identity) => {
            argv.extend([
                "ps".to_owned(),
                "--all".to_owned(),
                "--no-trunc".to_owned(),
                "--filter".to_owned(),
                format!("name=^/{}$", identity.name()),
            ]);
            argv.extend(["--format".to_owned(), "{{.ID}}".to_owned()]);
        }
        DockerOperation::DiscoverOwned(service) => {
            validate_service_instance(&service)?;
            argv.extend([
                "ps".to_owned(),
                "--all".to_owned(),
                "--no-trunc".to_owned(),
                "--filter".to_owned(),
                "label=io.zen-agent.schema=v0.20.0-m2".to_owned(),
                "--filter".to_owned(),
                format!("label=io.zen-agent.service={service}"),
                "--format".to_owned(),
                "{{.ID}}".to_owned(),
            ]);
        }
        DockerOperation::CopyOutput(id) => {
            validate_container_id(&id)?;
            argv.extend(["cp".to_owned(), format!("{id}:/output"), "-".to_owned()]);
        }
        DockerOperation::Remove(id) => {
            validate_container_id(&id)?;
            argv.extend(["rm".to_owned(), "--force".to_owned(), id]);
        }
    }
    DockerInvocation::new(
        PathBuf::from(&config.control.cli_path),
        argv,
        sanitized_platform_environment(),
        Vec::new(),
        Duration::from_secs(config.control.control_timeout_seconds),
        max_output_bytes,
    )
}

const CANARY_INSPECT_FORMAT: &str = r#"{"id":{{json .Id}},"read_only_rootfs":{{json .HostConfig.ReadonlyRootfs}},"network_mode":{{json .HostConfig.NetworkMode}},"ipc_mode":{{json .HostConfig.IpcMode}},"pids_limit":{{json .HostConfig.PidsLimit}},"memory":{{json .HostConfig.Memory}},"memory_swap":{{json .HostConfig.MemorySwap}},"nano_cpus":{{json .HostConfig.NanoCpus}},"cap_drop":{{json .HostConfig.CapDrop}},"security_opt":{{json .HostConfig.SecurityOpt}},"user":{{json .Config.User}},"tmpfs":{{json .HostConfig.Tmpfs}},"mounts":{{json .Mounts}}}"#;
const VERSION_FORMAT: &str = r#"{"Client":{"Version":{{json .Client.Version}}},"Server":{"Version":{{json .Server.Version}},"ApiVersion":{{json .Server.APIVersion}},"Os":{{json .Server.Os}},"Arch":{{json .Server.Arch}}}}"#;
const INFO_FORMAT: &str = r#"{"Driver":{{json .Driver}}}"#;
const IMAGE_INSPECT_FORMAT: &str = r#"{"Id":{{json .Id}},"RepoDigests":{{json .RepoDigests}},"Os":{{json .Os}},"Architecture":{{json .Architecture}},"Config":{"Healthcheck":{{json (index .Config "Healthcheck")}},"Volumes":{{json (index .Config "Volumes")}}}}"#;
const PREPARED_INSPECT_FORMAT: &str = r#"{"Id":{{json .Id}},"State":{"Running":{{json .State.Running}}},"Image":{{json .Image}},"Path":{{json .Path}},"Args":{{json .Args}},"Config":{"User":{{json .Config.User}},"Env":{{json .Config.Env}},"Entrypoint":{{json .Config.Entrypoint}},"Healthcheck":{{json .Config.Healthcheck}},"Volumes":{{json .Config.Volumes}},"Labels":{{json .Config.Labels}}},"HostConfig":{"ReadonlyRootfs":{{json .HostConfig.ReadonlyRootfs}},"NetworkMode":{{json .HostConfig.NetworkMode}},"IpcMode":{{json .HostConfig.IpcMode}},"PidsLimit":{{json .HostConfig.PidsLimit}},"Memory":{{json .HostConfig.Memory}},"MemorySwap":{{json .HostConfig.MemorySwap}},"NanoCpus":{{json .HostConfig.NanoCpus}},"CapDrop":{{json .HostConfig.CapDrop}},"SecurityOpt":{{json .HostConfig.SecurityOpt}},"Tmpfs":{{json .HostConfig.Tmpfs}}},"Mounts":[{{range $index, $mount := .Mounts}}{{if $index}},{{end}}{"Type":{{json $mount.Type}},"Source":{{json $mount.Source}},"Destination":{{json $mount.Destination}},"RW":{{json $mount.RW}}}{{end}}]}"#;
const RECONCILE_INSPECT_FORMAT: &str = r#"{"Id":{{json .Id}},"State":{"Status":{{json .State.Status}},"Running":{{json .State.Running}}},"Config":{"Labels":{{json .Config.Labels}}}}"#;

fn validate_container_id(id: &str) -> Result<(), DockerTransportError> {
    if id.len() < 12 || id.len() > 64 || !id.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return Err(DockerTransportError::InvalidInvocation);
    }
    Ok(())
}

fn validate_service_instance(value: &str) -> Result<(), DockerTransportError> {
    if value.is_empty()
        || value.len() > 256
        || value.trim() != value
        || value.chars().any(char::is_control)
    {
        return Err(DockerTransportError::InvalidInvocation);
    }
    Ok(())
}

pub(crate) fn sanitized_platform_environment() -> BTreeMap<String, String> {
    let mut result = BTreeMap::new();
    #[cfg(windows)]
    for name in ["SystemRoot", "WINDIR", "TEMP", "TMP"] {
        if let Some(value) = std::env::var_os(name) {
            result.insert(name.to_owned(), value.to_string_lossy().into_owned());
        }
    }
    #[cfg(unix)]
    {
        result.insert("LANG".to_owned(), "C".to_owned());
        result.insert("LC_ALL".to_owned(), "C".to_owned());
        result.insert("TMPDIR".to_owned(), "/tmp".to_owned());
    }
    result
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockerVersionIdentity {
    client_version: String,
    server_version: String,
    server_api_version: String,
    os: String,
    architecture: String,
    storage_driver: String,
}

impl DockerVersionIdentity {
    pub fn server_api_version(&self) -> &str {
        &self.server_api_version
    }
    pub fn platform(&self) -> String {
        format!("{}/{}", self.os, self.architecture)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VersionWire {
    #[serde(rename = "Client")]
    client: ClientWire,
    #[serde(rename = "Server")]
    server: ServerWire,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClientWire {
    #[serde(rename = "Version")]
    version: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ServerWire {
    #[serde(rename = "Version")]
    version: String,
    #[serde(rename = "ApiVersion")]
    api_version: String,
    #[serde(rename = "Os")]
    os: String,
    #[serde(rename = "Arch")]
    architecture: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InfoWire {
    #[serde(rename = "Driver")]
    driver: String,
}

pub fn parse_docker_version_identity(
    bytes: &[u8],
) -> Result<DockerVersionIdentity, SandboxRuntimeError> {
    if bytes.is_empty() || bytes.len() > 1024 * 1024 {
        return Err(backend_unavailable());
    }
    let wire: VersionWire = serde_json::from_slice(bytes).map_err(|_| backend_unavailable())?;
    for value in [
        &wire.client.version,
        &wire.server.version,
        &wire.server.api_version,
        &wire.server.os,
        &wire.server.architecture,
    ] {
        if value.is_empty() || value.len() > 128 || value.chars().any(char::is_control) {
            return Err(backend_unavailable());
        }
    }
    if wire.server.os != "linux" {
        return Err(backend_unavailable());
    }
    Ok(DockerVersionIdentity {
        client_version: wire.client.version,
        server_version: wire.server.version,
        server_api_version: wire.server.api_version,
        os: wire.server.os,
        architecture: wire.server.architecture,
        storage_driver: String::new(),
    })
}

pub fn parse_docker_info_storage_driver(bytes: &[u8]) -> Result<String, SandboxRuntimeError> {
    if bytes.is_empty() || bytes.len() > 1024 * 1024 {
        return Err(backend_unavailable());
    }
    let wire: InfoWire = serde_json::from_slice(bytes).map_err(|_| backend_unavailable())?;
    if wire.driver.is_empty()
        || wire.driver.len() > 128
        || wire.driver.chars().any(char::is_control)
    {
        return Err(backend_unavailable());
    }
    Ok(wire.driver)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockerImageIdentity {
    pub image_id: String,
    pub repository_digest: String,
    pub platform: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockerCanaryIdentity {
    pub container_id: String,
    pub daemon_controls: CapabilitySet,
}

/// Combines controls observed from the disposable Docker canary with controls enforced by the
/// adapter's snapshot, activation-protocol, lifecycle, and output-staging paths. Keeping the two
/// sets separate prevents a Docker inspect result from claiming host-side guarantees that it
/// cannot observe.
pub fn docker_adapter_supported_controls(canary: &DockerCanaryIdentity) -> CapabilitySet {
    CapabilitySet::new(canary.daemon_controls.iter().chain([
        SandboxControl::FilesystemPolicy,
        SandboxControl::EnvironmentAllowlist,
        SandboxControl::SuspendedStart,
        SandboxControl::DiskLimit,
        SandboxControl::ScratchLimit,
        SandboxControl::WallClockLimit,
        SandboxControl::InputLimit,
        SandboxControl::OutputLimit,
    ]))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CanaryWire {
    id: String,
    read_only_rootfs: bool,
    network_mode: String,
    ipc_mode: String,
    pids_limit: i64,
    memory: i64,
    memory_swap: i64,
    nano_cpus: i64,
    cap_drop: Option<Vec<String>>,
    security_opt: Option<Vec<String>>,
    user: String,
    tmpfs: BTreeMap<String, String>,
    mounts: Vec<CanaryMountWire>,
}

#[derive(Deserialize)]
struct CanaryMountWire {
    #[serde(rename = "Destination")]
    destination: String,
}

pub fn parse_docker_canary_identity(
    bytes: &[u8],
    expected_id: &str,
    config: &DockerSandboxProfileConfig,
) -> Result<DockerCanaryIdentity, SandboxRuntimeError> {
    if bytes.is_empty() || bytes.len() > 1024 * 1024 {
        return Err(backend_unavailable());
    }
    let wire: CanaryWire = serde_json::from_slice(bytes).map_err(|_| backend_unavailable())?;
    validate_container_id(&wire.id).map_err(|_| backend_unavailable())?;
    let expected_tmpfs = BTreeMap::from([
        (
            "/tmp",
            format!(
                "rw,noexec,nosuid,nodev,size={}m,nr_inodes={}",
                config.tmpfs_mb, config.inode_limits.tmpfs
            ),
        ),
        (
            "/scratch",
            format!(
                "rw,noexec,nosuid,nodev,size={}m,nr_inodes={}",
                config.scratch_mb, config.inode_limits.scratch
            ),
        ),
        (
            "/output",
            format!(
                "rw,noexec,nosuid,nodev,size={}m,nr_inodes={}",
                config.output_mb, config.inode_limits.output
            ),
        ),
    ]);
    let user = format!(
        "{}:{}",
        config.container_identity.uid, config.container_identity.gid
    );
    let no_shm_mount = wire
        .mounts
        .iter()
        .all(|mount| mount.destination != "/dev/shm");
    if wire.id != expected_id
        || !wire.read_only_rootfs
        || wire.network_mode != "none"
        || wire.ipc_mode != "none"
        || wire.pids_limit != i64::from(config.pids_limit)
        || wire.memory != mib_i64(config.memory_mb)?
        || wire.memory_swap != mib_i64(config.memory_mb)?
        || wire.nano_cpus != i64::from(config.cpu_millis) * 1_000_000
        || wire.cap_drop.as_deref() != Some(&["ALL".to_owned()])
        || !wire.security_opt.as_deref().is_some_and(|values| {
            values.iter().any(|value| {
                matches!(
                    value.as_str(),
                    "no-new-privileges" | "no-new-privileges:true" | "no-new-privileges=true"
                )
            })
        })
        || wire.user != user
        || wire.tmpfs.len() != expected_tmpfs.len()
        || expected_tmpfs
            .iter()
            .any(|(target, options)| wire.tmpfs.get(*target) != Some(options))
        || !no_shm_mount
    {
        return Err(backend_unavailable());
    }
    Ok(DockerCanaryIdentity {
        container_id: wire.id,
        daemon_controls: CapabilitySet::new([
            SandboxControl::ReadOnlyRoot,
            SandboxControl::NetworkIsolation,
            SandboxControl::ProcessTreeContainment,
            SandboxControl::CpuLimit,
            SandboxControl::MemoryLimit,
            SandboxControl::PidsLimit,
            SandboxControl::WritableLayerLimit,
            SandboxControl::ResourceIdentity,
            SandboxControl::NoNewPrivileges,
            SandboxControl::RestrictedIdentity,
            SandboxControl::RunAsNonRoot,
        ]),
    })
}

fn mib_i64(value: u64) -> Result<i64, SandboxRuntimeError> {
    value
        .checked_mul(1024 * 1024)
        .and_then(|bytes| i64::try_from(bytes).ok())
        .ok_or_else(backend_unavailable)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ImageWire {
    #[serde(rename = "Id")]
    id: String,
    #[serde(rename = "RepoDigests")]
    repo_digests: Vec<String>,
    #[serde(rename = "Os")]
    os: String,
    #[serde(rename = "Architecture")]
    architecture: String,
    #[serde(rename = "Config")]
    config: ImageConfigWire,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ImageConfigWire {
    #[serde(rename = "Healthcheck")]
    healthcheck: Option<serde_json::Value>,
    #[serde(rename = "Volumes")]
    volumes: Option<serde_json::Value>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IdentityManifestWire {
    schema_revision: String,
    image: String,
    platform: String,
    index_digest: Option<String>,
    manifest_digest: String,
    config_digest: String,
}

pub fn parse_docker_image_identity(
    image_bytes: &[u8],
    manifest_bytes: &[u8],
    config: &DockerSandboxProfileConfig,
) -> Result<DockerImageIdentity, SandboxRuntimeError> {
    if image_bytes.len() > 1024 * 1024 || manifest_bytes.len() > 64 * 1024 {
        return Err(image_stale());
    }
    let image: ImageWire = serde_json::from_slice(image_bytes).map_err(|_| image_stale())?;
    let manifest_hash = format!("{:x}", Sha256::digest(manifest_bytes));
    let manifest: IdentityManifestWire =
        serde_json::from_slice(manifest_bytes).map_err(|_| image_stale())?;
    let expected_repo = config.image.clone();
    let expected_platform = config.image_identity.platform.clone();
    // A full local image ID is already its immutable config digest. Repository
    // references retain the existing RepoDigests check; tags never qualify.
    let local_image = expected_repo.strip_prefix("sha256:").is_some_and(|s| {
        s.len() == 64
            && s.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    });
    let reference_matches = if local_image {
        expected_repo == image.id
            && expected_repo == manifest.manifest_digest
            && expected_repo == manifest.config_digest
            && manifest.index_digest.is_none()
    } else {
        image
            .repo_digests
            .iter()
            .any(|value| value == &expected_repo)
    };
    if manifest_hash != config.image_identity.metadata_sha256
        || manifest.schema_revision != "v0.20.0-image-identity-v1"
        || manifest.image != expected_repo
        || manifest.platform != expected_platform
        || manifest.index_digest != config.image_identity.index_digest
        || manifest.manifest_digest != config.image_identity.manifest_digest
        || manifest.config_digest != config.image_identity.config_digest
        || image.id != config.image_identity.config_digest
        || !reference_matches
        || format!("{}/{}", image.os, image.architecture) != expected_platform
        || image.config.healthcheck.is_some()
        || image.config.volumes.is_some()
    {
        return Err(image_stale());
    }
    Ok(DockerImageIdentity {
        image_id: image.id,
        repository_digest: expected_repo,
        platform: expected_platform,
    })
}

pub fn verify_cli_file_identity(
    config: &DockerSandboxProfileConfig,
) -> Result<SecurityDigest, SandboxRuntimeError> {
    let path = Path::new(&config.control.cli_path);
    let path_metadata_before =
        std::fs::symlink_metadata(path).map_err(|_| backend_unavailable())?;
    if !path_metadata_before.is_file() || path_metadata_before.file_type().is_symlink() {
        return Err(backend_unavailable());
    }
    let canonical_before = std::fs::canonicalize(path).map_err(|_| backend_unavailable())?;
    let mut file = open_regular_file_no_follow(path).map_err(|_| backend_unavailable())?;
    let handle_metadata_before = file.metadata().map_err(|_| backend_unavailable())?;
    #[cfg(windows)]
    let windows_identity_before = windows_file_identity(&file)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer).map_err(|_| backend_unavailable())?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    let handle_metadata_after = file.metadata().map_err(|_| backend_unavailable())?;
    #[cfg(windows)]
    let windows_identity_after = windows_file_identity(&file)?;
    let path_metadata_after = std::fs::symlink_metadata(path).map_err(|_| backend_unavailable())?;
    #[cfg(windows)]
    let windows_path_identity = windows_file_identity(
        &open_regular_file_no_follow(path).map_err(|_| backend_unavailable())?,
    )?;
    let canonical_after = std::fs::canonicalize(path).map_err(|_| backend_unavailable())?;
    if canonical_before != canonical_after
        || !path_metadata_after.is_file()
        || path_metadata_after.file_type().is_symlink()
        || !same_file_snapshot(&handle_metadata_before, &handle_metadata_after)
        || !same_file_snapshot(&handle_metadata_after, &path_metadata_after)
    {
        return Err(backend_unavailable());
    }
    #[cfg(windows)]
    if windows_identity_before != windows_identity_after
        || windows_identity_after != windows_path_identity
    {
        return Err(backend_unavailable());
    }
    let hash = format!("{:x}", hasher.finalize());
    if config
        .control
        .cli_sha256
        .as_ref()
        .is_some_and(|expected| expected != &hash)
    {
        return Err(backend_unavailable());
    }
    SecurityDigest::parse(format!("sha256:{hash}")).map_err(|_| backend_unavailable())
}

pub fn verify_local_endpoint_identity(
    config: &DockerSandboxProfileConfig,
) -> Result<SecurityDigest, SandboxRuntimeError> {
    platform_endpoint_identity(config)
}

#[cfg(unix)]
fn platform_endpoint_identity(
    config: &DockerSandboxProfileConfig,
) -> Result<SecurityDigest, SandboxRuntimeError> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};

    let raw_path = config
        .control
        .endpoint
        .strip_prefix("unix://")
        .ok_or_else(backend_unavailable)?;
    let path = Path::new(raw_path);
    let metadata = std::fs::symlink_metadata(path).map_err(|_| backend_unavailable())?;
    if !metadata.file_type().is_socket()
        || metadata.file_type().is_symlink()
        || std::fs::canonicalize(path).map_err(|_| backend_unavailable())? != path
    {
        return Err(backend_unavailable());
    }
    let rule = format!(
        "{}:{}:{:04o}",
        metadata.uid(),
        metadata.gid(),
        metadata.mode() & 0o7777
    );
    if !config.control.allowed_endpoint_owners.contains(&rule) {
        return Err(backend_unavailable());
    }
    digest_identity(&format!(
        "{}:{}:{}:{}:{}:{}",
        path.display(),
        metadata.dev(),
        metadata.ino(),
        metadata.uid(),
        metadata.gid(),
        metadata.mode() & 0o7777
    ))
}

#[cfg(windows)]
fn platform_endpoint_identity(
    config: &DockerSandboxProfileConfig,
) -> Result<SecurityDigest, SandboxRuntimeError> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId;
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

    let name = config
        .control
        .endpoint
        .strip_prefix("npipe:////./pipe/")
        .ok_or_else(backend_unavailable)?;
    if name.is_empty() || name.contains(['/', '\\']) {
        return Err(backend_unavailable());
    }
    let pipe_path = format!(r"\\.\pipe\{name}");
    let pipe = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&pipe_path)
        .map_err(|_| backend_unavailable())?;
    let pipe_handle = pipe.as_raw_handle() as HANDLE;
    let acl_identity = windows_handle_security_identity(
        pipe_handle,
        &config.control.allowed_endpoint_owners,
        None,
    )?;
    let mut server_pid = 0_u32;
    if unsafe { GetNamedPipeServerProcessId(pipe_handle, &mut server_pid) } == 0 || server_pid == 0
    {
        return Err(backend_unavailable());
    }
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, server_pid) };
    if process.is_null() {
        return Err(backend_unavailable());
    }
    let process_path = query_process_path(process);
    unsafe {
        CloseHandle(process);
    }
    let process_path = process_path?;
    let canonical_process =
        std::fs::canonicalize(&process_path).map_err(|_| backend_unavailable())?;
    let server = config
        .control
        .windows_pipe_servers
        .iter()
        .find(|candidate| {
            std::fs::canonicalize(&candidate.executable_path)
                .ok()
                .is_some_and(|allowed| {
                    allowed
                        .to_string_lossy()
                        .eq_ignore_ascii_case(&canonical_process.to_string_lossy())
                })
        })
        .ok_or_else(backend_unavailable)?;
    let server_hash = hash_stable_path(&canonical_process)?;
    if server_hash != server.sha256 {
        return Err(backend_unavailable());
    }
    digest_identity(&format!(
        "{}:{}:{}:{}:{}",
        pipe_path,
        server_pid,
        canonical_process.display(),
        server_hash,
        acl_identity.as_str()
    ))
}

#[cfg(windows)]
fn query_process_path(
    process: windows_sys::Win32::Foundation::HANDLE,
) -> Result<PathBuf, SandboxRuntimeError> {
    use windows_sys::Win32::System::Threading::QueryFullProcessImageNameW;
    let mut buffer = vec![0_u16; 32_768];
    let mut length = u32::try_from(buffer.len()).map_err(|_| backend_unavailable())?;
    if unsafe { QueryFullProcessImageNameW(process, 0, buffer.as_mut_ptr(), &mut length) } == 0 {
        return Err(backend_unavailable());
    }
    buffer.truncate(usize::try_from(length).map_err(|_| backend_unavailable())?);
    Ok(PathBuf::from(
        String::from_utf16(&buffer).map_err(|_| backend_unavailable())?,
    ))
}

#[cfg(windows)]
struct WindowsAuthority {
    owner: String,
    writers: Vec<(String, u32)>,
    dacl_protected: bool,
}

#[cfg(windows)]
fn read_windows_handle_authority(
    handle: windows_sys::Win32::Foundation::HANDLE,
) -> Result<WindowsAuthority, SandboxRuntimeError> {
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, GetSecurityInfo, SE_KERNEL_OBJECT,
    };
    use windows_sys::Win32::Security::{
        GetAce, GetSecurityDescriptorControl, MapGenericMask, ACCESS_ALLOWED_ACE, ACL,
        DACL_SECURITY_INFORMATION, GENERIC_MAPPING, OWNER_SECURITY_INFORMATION, PSID,
        SE_DACL_PROTECTED,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        DELETE, FILE_ALL_ACCESS, FILE_APPEND_DATA, FILE_DELETE_CHILD, FILE_GENERIC_EXECUTE,
        FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_WRITE_ATTRIBUTES, FILE_WRITE_DATA,
        FILE_WRITE_EA, WRITE_DAC, WRITE_OWNER,
    };
    use windows_sys::Win32::System::SystemServices::{
        ACCESS_ALLOWED_ACE_TYPE, ACCESS_DENIED_ACE_TYPE,
    };

    let mut owner: PSID = std::ptr::null_mut();
    let mut dacl: *mut ACL = std::ptr::null_mut();
    let mut descriptor: windows_sys::Win32::Security::PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    let status = unsafe {
        GetSecurityInfo(
            handle,
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            std::ptr::null_mut(),
            &mut dacl,
            std::ptr::null_mut(),
            &mut descriptor,
        )
    };
    if status != 0 || owner.is_null() || dacl.is_null() || descriptor.is_null() {
        if !descriptor.is_null() {
            unsafe { LocalFree(descriptor.cast()) };
        }
        return Err(backend_unavailable());
    }
    let result = (|| {
        let owner_sid = sid_string(owner)?;
        let mut writers = Vec::new();
        let mut control = 0;
        let mut revision = 0;
        if unsafe { GetSecurityDescriptorControl(descriptor, &mut control, &mut revision) } == 0 {
            return Err(backend_unavailable());
        }
        // File, directory and named-pipe generic rights share these bit positions. In a
        // directory WRITE_DATA/APPEND_DATA are ADD_FILE/ADD_SUBDIRECTORY; in a pipe the
        // latter is CREATE_PIPE_INSTANCE. Never intersect FILE_GENERIC_WRITE itself:
        // it also contains READ_CONTROL/SYNCHRONIZE, both legitimate read-only rights.
        let mapping = GENERIC_MAPPING {
            GenericRead: FILE_GENERIC_READ,
            GenericWrite: FILE_GENERIC_WRITE,
            GenericExecute: FILE_GENERIC_EXECUTE,
            GenericAll: FILE_ALL_ACCESS,
        };
        let write_mask = FILE_WRITE_DATA
            | FILE_APPEND_DATA
            | FILE_WRITE_EA
            | FILE_WRITE_ATTRIBUTES
            | FILE_DELETE_CHILD
            | DELETE
            | WRITE_DAC
            | WRITE_OWNER;
        let ace_count = unsafe { (*dacl).AceCount };
        for index in 0..u32::from(ace_count) {
            let mut ace: *mut c_void = std::ptr::null_mut();
            if unsafe { GetAce(dacl, index, &mut ace) } == 0 || ace.is_null() {
                return Err(backend_unavailable());
            }
            let header = unsafe { &*(ace as *const windows_sys::Win32::Security::ACE_HEADER) };
            if !matches!(
                u32::from(header.AceType),
                ACCESS_ALLOWED_ACE_TYPE | ACCESS_DENIED_ACE_TYPE
            ) {
                return Err(backend_unavailable());
            }
            if u32::from(header.AceType) != ACCESS_ALLOWED_ACE_TYPE {
                continue;
            }
            let allowed_ace = unsafe { &*(ace as *const ACCESS_ALLOWED_ACE) };
            let mut expanded = allowed_ace.Mask;
            unsafe {
                MapGenericMask(&mut expanded, &mapping);
            }
            // Inherit-only ACEs can mutate descendants and remain subject to the same
            // closed trustee policy. Deny ACEs never justify accepting an untrusted allow.
            if expanded & write_mask != 0 {
                let sid = std::ptr::addr_of!(allowed_ace.SidStart) as PSID;
                let sid = sid_string(sid)?;
                writers.push((sid, expanded));
            }
        }
        writers.sort();
        Ok(WindowsAuthority {
            owner: owner_sid,
            writers,
            dacl_protected: control & SE_DACL_PROTECTED != 0,
        })
    })();
    fn sid_string(sid: PSID) -> Result<String, SandboxRuntimeError> {
        let mut value = std::ptr::null_mut();
        if unsafe { ConvertSidToStringSidW(sid, &mut value) } == 0 || value.is_null() {
            return Err(backend_unavailable());
        }
        let mut length = 0_usize;
        while unsafe { *value.add(length) } != 0 {
            length += 1;
            if length > 256 {
                unsafe { LocalFree(value.cast()) };
                return Err(backend_unavailable());
            }
        }
        let result = String::from_utf16(unsafe { std::slice::from_raw_parts(value, length) })
            .map_err(|_| backend_unavailable());
        unsafe { LocalFree(value.cast()) };
        result
    }

    unsafe { LocalFree(descriptor.cast()) };
    result
}

#[cfg(windows)]
fn windows_handle_security_identity(
    handle: windows_sys::Win32::Foundation::HANDLE,
    allowed: &std::collections::BTreeSet<String>,
    required_owner: Option<&str>,
) -> Result<SecurityDigest, SandboxRuntimeError> {
    let authority = read_windows_handle_authority(handle)?;
    if !allowed.contains(&authority.owner)
        || required_owner.is_some_and(|required| required != authority.owner)
        || authority
            .writers
            .iter()
            .any(|(sid, _)| !allowed.contains(sid))
    {
        return Err(backend_unavailable());
    }
    let mut identities = vec![format!(
        "owner:{}:protected:{}",
        authority.owner, authority.dacl_protected
    )];
    identities.extend(
        authority
            .writers
            .iter()
            .map(|(sid, mask)| format!("write:{sid}:{mask:08x}")),
    );
    digest_identity(&identities.join("|"))
}

#[cfg(windows)]
pub(crate) fn verify_windows_path_authority(
    path: &Path,
    policy: &DockerServiceRootPolicy,
) -> Result<SecurityDigest, SandboxRuntimeError> {
    use windows_sys::Win32::Foundation::CloseHandle;
    let handle = open_windows_path_for_security(path)?;
    let security = (|| {
        if path == policy.root && !read_windows_handle_authority(handle)?.dacl_protected {
            return Err(backend_unavailable());
        }
        windows_handle_security_identity(
            handle,
            &policy.allowed_write_principals,
            Some(&policy.service_identity),
        )
    })();
    let result = security.and_then(|security| {
        let identity = windows_handle_file_identity(handle)?;
        digest_identity(&format!(
            "{}:{}:{}:{}",
            path.display(),
            identity.0,
            identity.1,
            security.as_str()
        ))
    });
    unsafe { CloseHandle(handle) };
    result
}

#[cfg(windows)]
pub(crate) fn discover_windows_path_authority(
    path: &Path,
) -> Result<(String, std::collections::BTreeSet<String>), SandboxRuntimeError> {
    use windows_sys::Win32::Foundation::CloseHandle;
    let handle = open_windows_path_for_security(path)?;
    let result = read_windows_handle_authority(handle).map(|authority| {
        let mut allowed = authority
            .writers
            .into_iter()
            .map(|(sid, _)| sid)
            .collect::<std::collections::BTreeSet<_>>();
        allowed.insert(authority.owner.clone());
        (authority.owner, allowed)
    });
    unsafe { CloseHandle(handle) };
    result
}

#[cfg(windows)]
fn open_windows_path_for_security(
    path: &Path,
) -> Result<windows_sys::Win32::Foundation::HANDLE, SandboxRuntimeError> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE,
        FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, READ_CONTROL,
    };
    let mut wide = path.as_os_str().encode_wide().collect::<Vec<_>>();
    wide.push(0);
    let handle: HANDLE = unsafe {
        CreateFileW(
            wide.as_ptr(),
            READ_CONTROL,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(backend_unavailable());
    }
    Ok(handle)
}

#[cfg(unix)]
pub(crate) fn verify_unix_path_authority(
    path: &Path,
    policy: &DockerServiceRootPolicy,
) -> Result<SecurityDigest, SandboxRuntimeError> {
    use std::os::unix::fs::MetadataExt;
    let metadata = std::fs::symlink_metadata(path).map_err(|_| backend_unavailable())?;
    let owner = metadata.uid().to_string();
    if metadata.file_type().is_symlink()
        || owner != policy.service_identity
        || !policy.allowed_write_principals.contains(&owner)
        || metadata.mode() & 0o022 != 0
    {
        return Err(backend_unavailable());
    }
    digest_identity(&format!(
        "{}:{}:{}:{}:{}",
        path.display(),
        metadata.dev(),
        metadata.ino(),
        metadata.uid(),
        metadata.mode() & 0o7777
    ))
}

pub(crate) fn verify_service_path_chain(
    path: &Path,
    policy: &DockerServiceRootPolicy,
) -> Result<SecurityDigest, SandboxRuntimeError> {
    if !path.is_absolute() || !policy.root.is_absolute() {
        return Err(backend_unavailable());
    }
    let canonical = std::fs::canonicalize(path).map_err(|_| backend_unavailable())?;
    let relative = canonical
        .strip_prefix(&policy.root)
        .map_err(|_| backend_unavailable())?;
    if relative
        .components()
        .any(|component| !matches!(component, std::path::Component::Normal(_)))
    {
        return Err(backend_unavailable());
    }
    let mut current = policy.root.clone();
    let mut identities = Vec::new();
    #[cfg(windows)]
    identities.push(verify_windows_path_authority(&current, policy)?);
    #[cfg(unix)]
    identities.push(verify_unix_path_authority(&current, policy)?);
    for component in relative.components() {
        let std::path::Component::Normal(component) = component else {
            return Err(backend_unavailable());
        };
        current.push(component);
        #[cfg(windows)]
        identities.push(verify_windows_path_authority(&current, policy)?);
        #[cfg(unix)]
        identities.push(verify_unix_path_authority(&current, policy)?);
    }
    if canonical != current {
        return Err(backend_unavailable());
    }
    let mut hasher = Sha256::new();
    hasher.update(b"zen-agent-service-path-chain-v1\0");
    for identity in identities {
        hasher.update(identity.as_str().as_bytes());
        hasher.update(b"\0");
    }
    SecurityDigest::parse(format!("sha256:{:x}", hasher.finalize()))
        .map_err(|_| backend_unavailable())
}

fn verify_cli_path_chain(
    path: &Path,
    trust_root: &Path,
    allowed_owners: &BTreeSet<String>,
    allowed_writers: &BTreeSet<String>,
) -> Result<SecurityDigest, SandboxRuntimeError> {
    if !path.is_absolute()
        || !trust_root.is_absolute()
        || allowed_owners.is_empty()
        || allowed_writers.is_empty()
        || !allowed_owners.is_subset(allowed_writers)
    {
        return Err(backend_unavailable());
    }
    let root_metadata = std::fs::symlink_metadata(trust_root).map_err(|_| backend_unavailable())?;
    if !root_metadata.is_dir() || path_is_link_or_reparse(&root_metadata) {
        return Err(backend_unavailable());
    }
    let lexical_relative = path
        .strip_prefix(trust_root)
        .map_err(|_| backend_unavailable())?;
    if lexical_relative.as_os_str().is_empty()
        || lexical_relative
            .components()
            .any(|component| !matches!(component, std::path::Component::Normal(_)))
    {
        return Err(backend_unavailable());
    }
    let canonical_root = std::fs::canonicalize(trust_root).map_err(|_| backend_unavailable())?;
    let canonical_path = std::fs::canonicalize(path).map_err(|_| backend_unavailable())?;
    let canonical_relative = canonical_path
        .strip_prefix(&canonical_root)
        .map_err(|_| backend_unavailable())?;
    if canonical_relative.as_os_str().is_empty()
        || canonical_relative
            .components()
            .any(|component| !matches!(component, std::path::Component::Normal(_)))
    {
        return Err(backend_unavailable());
    }

    let mut current = trust_root.to_path_buf();
    let mut identities = vec![verify_cli_path_component(
        &current,
        false,
        allowed_owners,
        allowed_writers,
    )?];
    let component_count = lexical_relative.components().count();
    for (index, component) in lexical_relative.components().enumerate() {
        let std::path::Component::Normal(component) = component else {
            return Err(backend_unavailable());
        };
        current.push(component);
        identities.push(verify_cli_path_component(
            &current,
            index + 1 == component_count,
            allowed_owners,
            allowed_writers,
        )?);
    }
    if std::fs::canonicalize(&current).map_err(|_| backend_unavailable())? != canonical_path {
        return Err(backend_unavailable());
    }
    let mut hasher = Sha256::new();
    hasher.update(b"zen-agent-docker-cli-path-chain-v1\0");
    for identity in identities {
        hasher.update(identity.as_str().as_bytes());
        hasher.update(b"\0");
    }
    SecurityDigest::parse(format!("sha256:{:x}", hasher.finalize()))
        .map_err(|_| backend_unavailable())
}

fn verify_cli_path_component(
    path: &Path,
    leaf: bool,
    allowed_owners: &BTreeSet<String>,
    allowed_writers: &BTreeSet<String>,
) -> Result<SecurityDigest, SandboxRuntimeError> {
    let metadata = std::fs::symlink_metadata(path).map_err(|_| backend_unavailable())?;
    if path_is_link_or_reparse(&metadata)
        || (leaf && !metadata.is_file())
        || (!leaf && !metadata.is_dir())
    {
        return Err(backend_unavailable());
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::CloseHandle;
        let handle = open_windows_path_for_security(path)?;
        let result = (|| {
            let authority = read_windows_handle_authority(handle)?;
            if !allowed_owners.contains(&authority.owner)
                || authority
                    .writers
                    .iter()
                    .any(|(sid, _)| !allowed_writers.contains(sid))
            {
                return Err(backend_unavailable());
            }
            let identity = windows_handle_file_identity(handle)?;
            digest_identity(&format!(
                "{}:{}:{}:{}:{:?}",
                path.display(),
                identity.0,
                identity.1,
                authority.owner,
                authority.writers
            ))
        })();
        unsafe { CloseHandle(handle) };
        result
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let _ = allowed_writers;
        let owner = metadata.uid().to_string();
        if !allowed_owners.contains(&owner) || metadata.mode() & 0o022 != 0 {
            return Err(backend_unavailable());
        }
        digest_identity(&format!(
            "{}:{}:{}:{}:{}:{}",
            path.display(),
            metadata.dev(),
            metadata.ino(),
            metadata.uid(),
            metadata.gid(),
            metadata.mode() & 0o7777
        ))
    }
}

fn path_is_link_or_reparse(metadata: &std::fs::Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(unix)]
    {
        false
    }
}

#[cfg(windows)]
fn hash_stable_path(path: &Path) -> Result<String, SandboxRuntimeError> {
    let before = std::fs::symlink_metadata(path).map_err(|_| backend_unavailable())?;
    if !before.is_file() || before.file_type().is_symlink() {
        return Err(backend_unavailable());
    }
    let mut file = open_regular_file_no_follow(path).map_err(|_| backend_unavailable())?;
    let handle_before = file.metadata().map_err(|_| backend_unavailable())?;
    #[cfg(windows)]
    let windows_identity_before = windows_file_identity(&file)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer).map_err(|_| backend_unavailable())?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    let handle_after = file.metadata().map_err(|_| backend_unavailable())?;
    #[cfg(windows)]
    let windows_identity_after = windows_file_identity(&file)?;
    let after = std::fs::symlink_metadata(path).map_err(|_| backend_unavailable())?;
    #[cfg(windows)]
    let windows_path_identity = windows_file_identity(
        &open_regular_file_no_follow(path).map_err(|_| backend_unavailable())?,
    )?;
    if !same_file_snapshot(&before, &handle_before)
        || !same_file_snapshot(&handle_before, &handle_after)
        || !same_file_snapshot(&handle_after, &after)
    {
        return Err(backend_unavailable());
    }
    #[cfg(windows)]
    if windows_identity_before != windows_identity_after
        || windows_identity_after != windows_path_identity
    {
        return Err(backend_unavailable());
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn read_stable_path(path: &Path, max_bytes: usize) -> Result<Vec<u8>, SandboxRuntimeError> {
    let before = std::fs::symlink_metadata(path).map_err(|_| image_stale())?;
    if !before.is_file() || before.file_type().is_symlink() || before.len() > max_bytes as u64 {
        return Err(image_stale());
    }
    let mut file = open_regular_file_no_follow(path).map_err(|_| image_stale())?;
    let handle_before = file.metadata().map_err(|_| image_stale())?;
    #[cfg(windows)]
    let windows_identity_before = windows_file_identity(&file).map_err(|_| image_stale())?;
    let mut bytes = Vec::with_capacity(usize::try_from(before.len()).unwrap_or(max_bytes));
    file.by_ref()
        .take(u64::try_from(max_bytes).map_err(|_| image_stale())? + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| image_stale())?;
    if bytes.len() > max_bytes {
        return Err(image_stale());
    }
    let handle_after = file.metadata().map_err(|_| image_stale())?;
    let after = std::fs::symlink_metadata(path).map_err(|_| image_stale())?;
    #[cfg(windows)]
    let windows_identity_after = windows_file_identity(&file).map_err(|_| image_stale())?;
    #[cfg(windows)]
    let windows_path_identity =
        windows_file_identity(&open_regular_file_no_follow(path).map_err(|_| image_stale())?)
            .map_err(|_| image_stale())?;
    if !same_file_snapshot(&before, &handle_before)
        || !same_file_snapshot(&handle_before, &handle_after)
        || !same_file_snapshot(&handle_after, &after)
    {
        return Err(image_stale());
    }
    #[cfg(windows)]
    if windows_identity_before != windows_identity_after
        || windows_identity_after != windows_path_identity
    {
        return Err(image_stale());
    }
    Ok(bytes)
}

fn digest_identity(value: &str) -> Result<SecurityDigest, SandboxRuntimeError> {
    SecurityDigest::parse(format!("sha256:{:x}", Sha256::digest(value.as_bytes())))
        .map_err(|_| backend_unavailable())
}

pub fn verify_cli_authority(
    config: &DockerSandboxProfileConfig,
) -> Result<SecurityDigest, SandboxRuntimeError> {
    let path = Path::new(&config.control.cli_path);
    verify_cli_path_chain(
        path,
        Path::new(&config.control.cli_trust_root),
        &config.control.allowed_cli_owners,
        &config.control.allowed_cli_write_principals,
    )
}

struct CliPathGuard {
    #[cfg(unix)]
    _leaf: std::fs::File,
    #[cfg(windows)]
    _components: Vec<WindowsPathLock>,
}

#[cfg(windows)]
struct WindowsPathLock(windows_sys::Win32::Foundation::HANDLE);

// Windows kernel handles are process-wide values and may be closed from a
// different thread than the one that opened them. Ownership remains unique in
// this RAII wrapper while async transports move the guard between executors.
#[cfg(windows)]
unsafe impl Send for WindowsPathLock {}

#[cfg(windows)]
impl Drop for WindowsPathLock {
    fn drop(&mut self) {
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
    }
}

fn lock_cli_for_invocation(
    config: &DockerSandboxProfileConfig,
) -> Result<CliPathGuard, SandboxRuntimeError> {
    lock_cli_path_chain(
        Path::new(&config.control.cli_path),
        Path::new(&config.control.cli_trust_root),
    )
}

fn lock_cli_path_chain(
    path: &Path,
    trust_root: &Path,
) -> Result<CliPathGuard, SandboxRuntimeError> {
    let root_metadata = std::fs::symlink_metadata(trust_root).map_err(|_| backend_unavailable())?;
    if !root_metadata.is_dir() || path_is_link_or_reparse(&root_metadata) {
        return Err(backend_unavailable());
    }
    let lexical_relative = path
        .strip_prefix(trust_root)
        .map_err(|_| backend_unavailable())?;
    if lexical_relative.as_os_str().is_empty()
        || lexical_relative
            .components()
            .any(|component| !matches!(component, std::path::Component::Normal(_)))
    {
        return Err(backend_unavailable());
    }
    let canonical_root = std::fs::canonicalize(trust_root).map_err(|_| backend_unavailable())?;
    let canonical_path = std::fs::canonicalize(path).map_err(|_| backend_unavailable())?;
    let canonical_relative = canonical_path
        .strip_prefix(&canonical_root)
        .map_err(|_| backend_unavailable())?;
    if canonical_relative.as_os_str().is_empty()
        || canonical_relative
            .components()
            .any(|component| !matches!(component, std::path::Component::Normal(_)))
    {
        return Err(backend_unavailable());
    }
    #[cfg(unix)]
    {
        let mut current = trust_root.to_path_buf();
        for component in lexical_relative.components() {
            let std::path::Component::Normal(component) = component else {
                return Err(backend_unavailable());
            };
            current.push(component);
            let metadata =
                std::fs::symlink_metadata(&current).map_err(|_| backend_unavailable())?;
            if path_is_link_or_reparse(&metadata) {
                return Err(backend_unavailable());
            }
        }
        let leaf =
            open_regular_file_no_follow(&canonical_path).map_err(|_| backend_unavailable())?;
        if !leaf
            .metadata()
            .map_err(|_| backend_unavailable())?
            .is_file()
        {
            return Err(backend_unavailable());
        }
        Ok(CliPathGuard { _leaf: leaf })
    }
    #[cfg(windows)]
    {
        let mut current = trust_root.to_path_buf();
        let mut components = vec![open_windows_path_lock(&current, false)?];
        let component_count = lexical_relative.components().count();
        for (index, component) in lexical_relative.components().enumerate() {
            let std::path::Component::Normal(component) = component else {
                return Err(backend_unavailable());
            };
            current.push(component);
            let metadata =
                std::fs::symlink_metadata(&current).map_err(|_| backend_unavailable())?;
            if path_is_link_or_reparse(&metadata) {
                return Err(backend_unavailable());
            }
            components.push(open_windows_path_lock(
                &current,
                index + 1 == component_count,
            )?);
        }
        if std::fs::canonicalize(&current).map_err(|_| backend_unavailable())? != canonical_path {
            return Err(backend_unavailable());
        }
        Ok(CliPathGuard {
            _components: components,
        })
    }
}

#[cfg(windows)]
fn open_windows_path_lock(path: &Path, leaf: bool) -> Result<WindowsPathLock, SandboxRuntimeError> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ,
        FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, READ_CONTROL,
    };
    let mut wide = path.as_os_str().encode_wide().collect::<Vec<_>>();
    wide.push(0);
    let share_mode = if leaf {
        FILE_SHARE_READ
    } else {
        FILE_SHARE_READ | FILE_SHARE_WRITE
    };
    let desired_access = if leaf {
        FILE_GENERIC_READ
    } else {
        READ_CONTROL
    };
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            desired_access,
            share_mode,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(backend_unavailable());
    }
    Ok(WindowsPathLock(handle))
}

fn same_file_snapshot(left: &std::fs::Metadata, right: &std::fs::Metadata) -> bool {
    if left.len() != right.len()
        || left.modified().ok() != right.modified().ok()
        || left.created().ok() != right.created().ok()
    {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        left.dev() == right.dev()
            && left.ino() == right.ino()
            && left.uid() == right.uid()
            && left.gid() == right.gid()
            && left.mode() == right.mode()
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        left.file_attributes() == right.file_attributes()
            && left.creation_time() == right.creation_time()
            && left.last_write_time() == right.last_write_time()
            && left.file_size() == right.file_size()
    }
}

#[cfg(windows)]
fn windows_file_identity(file: &std::fs::File) -> Result<(u32, u64), SandboxRuntimeError> {
    use std::os::windows::io::AsRawHandle;
    windows_handle_file_identity(file.as_raw_handle() as windows_sys::Win32::Foundation::HANDLE)
}

#[cfg(windows)]
fn windows_handle_file_identity(
    handle: windows_sys::Win32::Foundation::HANDLE,
) -> Result<(u32, u64), SandboxRuntimeError> {
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };
    let mut information = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(handle, &mut information) } == 0 {
        return Err(backend_unavailable());
    }
    Ok((
        information.dwVolumeSerialNumber,
        (u64::from(information.nFileIndexHigh) << 32) | u64::from(information.nFileIndexLow),
    ))
}

pub struct ProcessDockerCliTransport;
pub struct ProcessDockerAttachedProcess {
    child: tokio::process::Child,
    stdin: tokio::process::ChildStdin,
    stdout: tokio::process::ChildStdout,
    stderr: Option<tokio::task::JoinHandle<Result<Vec<u8>, DockerTransportError>>>,
}

#[async_trait]
impl DockerAttachedProcess for ProcessDockerAttachedProcess {
    async fn write_frame(
        &mut self,
        frame: &zen_agent_sandbox_protocol::Frame,
        limits: zen_agent_sandbox_protocol::ProtocolLimits,
    ) -> Result<(), DockerTransportError> {
        zen_agent_sandbox_protocol::write_frame(&mut self.stdin, frame, limits)
            .await
            .map_err(|_| DockerTransportError::ProtocolFailure)
    }

    async fn read_frame(
        &mut self,
        limits: zen_agent_sandbox_protocol::ProtocolLimits,
    ) -> Result<zen_agent_sandbox_protocol::Frame, DockerTransportError> {
        zen_agent_sandbox_protocol::read_frame(&mut self.stdout, limits)
            .await
            .map_err(|error| match error {
                zen_agent_sandbox_protocol::ProtocolViolation::Truncated => {
                    DockerTransportError::ProtocolTruncated
                }
                _ => DockerTransportError::ProtocolFailure,
            })
    }

    async fn wait(&mut self) -> Result<i32, DockerTransportError> {
        let status = self
            .child
            .wait()
            .await
            .map_err(|_| DockerTransportError::ProtocolFailure)?;
        if let Some(stderr) = self.stderr.take() {
            stderr
                .await
                .map_err(|_| DockerTransportError::ProtocolFailure)??;
        }
        Ok(status.code().unwrap_or(255))
    }

    async fn kill(&mut self) -> Result<(), DockerTransportError> {
        let _ = self.child.kill().await;
        let _ = self.child.wait().await;
        if let Some(stderr) = self.stderr.take() {
            let _ = stderr.await;
        }
        Ok(())
    }
}

#[async_trait]
impl DockerCliTransport for ProcessDockerCliTransport {
    async fn output(
        &self,
        invocation: DockerInvocation,
    ) -> Result<DockerCommandOutput, DockerTransportError> {
        let mut command = tokio::process::Command::new(invocation.program());
        command
            .env_clear()
            .envs(invocation.environment())
            .args(invocation.argv())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = command
            .spawn()
            .map_err(|_| DockerTransportError::SpawnFailed)?;
        if !invocation.stdin().is_empty() {
            let mut stdin = child
                .stdin
                .take()
                .ok_or(DockerTransportError::SpawnFailed)?;
            tokio::io::AsyncWriteExt::write_all(&mut stdin, invocation.stdin())
                .await
                .map_err(|_| DockerTransportError::ProtocolFailure)?;
        }
        drop(child.stdin.take());
        let stdout = child
            .stdout
            .take()
            .ok_or(DockerTransportError::SpawnFailed)?;
        let stderr = child
            .stderr
            .take()
            .ok_or(DockerTransportError::SpawnFailed)?;
        let readers = async {
            tokio::try_join!(
                read_bounded_output(stdout, invocation.max_output_bytes()),
                read_bounded_output(stderr, invocation.max_output_bytes())
            )
        };
        tokio::pin!(readers);
        let operation = async {
            tokio::select! {
                read_result = &mut readers => {
                    let streams = match read_result {
                        Ok(streams) => streams,
                        Err(error) => {
                            let _ = child.kill().await;
                            let _ = child.wait().await;
                            return Err(error);
                        }
                    };
                    let status = child.wait().await.map_err(|_| DockerTransportError::ProtocolFailure)?;
                    Ok((status, streams))
                }
                status = child.wait() => {
                    let status = status.map_err(|_| DockerTransportError::ProtocolFailure)?;
                    let streams = readers.await?;
                    Ok((status, streams))
                }
            }
        };
        let (status, (stdout, stderr)) =
            match tokio::time::timeout(invocation.timeout(), operation).await {
                Ok(result) => result?,
                Err(_) => {
                    let _ = child.kill().await;
                    let _ = child.wait().await;
                    return Err(DockerTransportError::TimedOut);
                }
            };
        if stdout.len().saturating_add(stderr.len()) > invocation.max_output_bytes() {
            return Err(DockerTransportError::OutputLimitExceeded);
        }
        Ok(DockerCommandOutput {
            exit_code: status.code().unwrap_or(255),
            stdout,
            stderr,
        })
    }

    async fn spawn_attached(
        &self,
        invocation: DockerInvocation,
    ) -> Result<Box<dyn DockerAttachedProcess>, DockerTransportError> {
        let mut command = tokio::process::Command::new(invocation.program());
        command
            .env_clear()
            .envs(invocation.environment())
            .args(invocation.argv())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = command
            .spawn()
            .map_err(|_| DockerTransportError::SpawnFailed)?;
        let stdin = child
            .stdin
            .take()
            .ok_or(DockerTransportError::SpawnFailed)?;
        let stdout = child
            .stdout
            .take()
            .ok_or(DockerTransportError::SpawnFailed)?;
        let stderr = child
            .stderr
            .take()
            .ok_or(DockerTransportError::SpawnFailed)?;
        let max_stderr_bytes = invocation.max_output_bytes();
        let stderr = tokio::spawn(read_bounded_output(stderr, max_stderr_bytes));
        Ok(Box::new(ProcessDockerAttachedProcess {
            child,
            stdin,
            stdout,
            stderr: Some(stderr),
        }))
    }
}

async fn read_bounded_output<R: tokio::io::AsyncRead + Unpin>(
    mut reader: R,
    max_bytes: usize,
) -> Result<Vec<u8>, DockerTransportError> {
    let mut output = Vec::with_capacity(max_bytes.min(64 * 1024));
    let mut buffer = [0_u8; 16 * 1024];
    loop {
        let read = reader
            .read(&mut buffer)
            .await
            .map_err(|_| DockerTransportError::ProtocolFailure)?;
        if read == 0 {
            return Ok(output);
        }
        if output.len().saturating_add(read) > max_bytes {
            return Err(DockerTransportError::OutputLimitExceeded);
        }
        output.extend_from_slice(&buffer[..read]);
    }
}

pub struct DockerControlPlane<T> {
    config: DockerSandboxProfileConfig,
    service_root: DockerServiceRootPolicy,
    service_instance: String,
    generation: BackendGeneration,
    environment_provider_digest: SecurityDigest,
    transport: Arc<T>,
}

#[async_trait]
pub trait DockerCanaryControl: super::DockerPrepareControl {
    async fn create_canary(
        &self,
        identity: &super::DockerCreateRecoveryIdentity,
    ) -> Result<DockerCommandOutput, SandboxRuntimeError>;

    async fn inspect_canary(
        &self,
        container_id: &str,
    ) -> Result<DockerCommandOutput, SandboxRuntimeError>;
}

pub async fn create_verified_docker_canary<C: DockerCanaryControl>(
    profile: &DockerSandboxProfileConfig,
    identity: &super::DockerCreateRecoveryIdentity,
    control: &C,
) -> Result<DockerCanaryIdentity, SandboxRuntimeError> {
    let created = match control.create_canary(identity).await {
        Ok(output) if output.exit_code == 0 => output,
        Ok(_) => {
            super::prepare::cleanup_docker_create_artifact(identity, control).await?;
            return Err(backend_unavailable());
        }
        Err(error) => {
            super::prepare::cleanup_docker_create_artifact(identity, control).await?;
            return Err(error);
        }
    };
    let container_id = match std::str::from_utf8(&created.stdout)
        .map(str::trim)
        .map_err(|_| backend_unavailable())
        .and_then(|id| {
            validate_container_id(id)
                .map_err(|_| backend_unavailable())
                .map(|_| id.to_owned())
        }) {
        Ok(container_id) => container_id,
        Err(error) => {
            super::prepare::cleanup_docker_create_artifact(identity, control).await?;
            return Err(error);
        }
    };
    let canary = match control.inspect_canary(&container_id).await {
        Ok(output) if output.exit_code == 0 => {
            parse_docker_canary_identity(&output.stdout, &container_id, profile)
        }
        Ok(_) => Err(backend_unavailable()),
        Err(error) => Err(error),
    };
    super::prepare::cleanup_docker_create_artifact(identity, control).await?;
    canary
}

impl<T: DockerCliTransport> DockerControlPlane<T> {
    pub(crate) async fn spawn_session(
        &self,
        arguments: Vec<String>,
        output_limit: usize,
    ) -> Result<Box<dyn DockerAttachedProcess>, SandboxRuntimeError> {
        let parent = std::env::vars().collect::<BTreeMap<_, _>>();
        reject_hostile_docker_environment(&parent).map_err(|_| backend_unavailable())?;
        let _cli_guard = lock_cli_for_invocation(&self.config)?;
        let cli_identity = verify_cli_file_identity(&self.config)?;
        let cli_authority = verify_cli_authority(&self.config)?;
        let endpoint = verify_local_endpoint_identity(&self.config)?;
        let control_dir = self.service_root.root.join("docker-control-config");
        let control_identity = ensure_empty_control_directory(&control_dir, &self.service_root)?;
        let mut argv = vec![
            "--host".into(),
            self.config.control.endpoint.clone(),
            "--config".into(),
            control_dir.to_string_lossy().into_owned(),
        ];
        argv.extend(arguments);
        let invocation = DockerInvocation::new(
            PathBuf::from(&self.config.control.cli_path),
            argv,
            sanitized_platform_environment(),
            Vec::new(),
            Duration::from_secs(30),
            output_limit,
        )
        .map_err(|_| backend_unavailable())?;
        let mut process = self
            .transport
            .spawn_attached(invocation)
            .await
            .map_err(|_| backend_unavailable())?;
        if verify_cli_file_identity(&self.config)? != cli_identity
            || verify_cli_authority(&self.config)? != cli_authority
            || verify_local_endpoint_identity(&self.config)? != endpoint
            || ensure_empty_control_directory(&control_dir, &self.service_root)? != control_identity
        {
            let _ = process.kill().await;
            return Err(backend_unavailable());
        }
        Ok(process)
    }

    /// Structured Session adapter only; retains the same CLI/socket/config identity
    /// checks as one-shot control without changing its closed operation grammar.
    pub(crate) async fn invoke_session(
        &self,
        arguments: Vec<String>,
        stdin: Vec<u8>,
        timeout: Duration,
        output_limit: usize,
    ) -> Result<DockerCommandOutput, SandboxRuntimeError> {
        let parent = std::env::vars().collect::<BTreeMap<_, _>>();
        reject_hostile_docker_environment(&parent).map_err(|_| backend_unavailable())?;
        let _cli_guard = lock_cli_for_invocation(&self.config)?;
        let cli_identity = verify_cli_file_identity(&self.config)?;
        let cli_authority = verify_cli_authority(&self.config)?;
        let endpoint = verify_local_endpoint_identity(&self.config)?;
        let control_dir = self.service_root.root.join("docker-control-config");
        let control_identity = ensure_empty_control_directory(&control_dir, &self.service_root)?;
        let mut argv = vec![
            "--host".into(),
            self.config.control.endpoint.clone(),
            "--config".into(),
            control_dir.to_string_lossy().into_owned(),
        ];
        argv.extend(arguments);
        let invocation = DockerInvocation::new(
            PathBuf::from(&self.config.control.cli_path),
            argv,
            sanitized_platform_environment(),
            stdin,
            timeout,
            output_limit,
        )
        .map_err(|_| backend_unavailable())?;
        let output = self
            .transport
            .output(invocation)
            .await
            .map_err(|_| backend_unavailable())?;
        if verify_cli_file_identity(&self.config)? != cli_identity
            || verify_cli_authority(&self.config)? != cli_authority
            || verify_local_endpoint_identity(&self.config)? != endpoint
            || ensure_empty_control_directory(&control_dir, &self.service_root)? != control_identity
        {
            return Err(backend_unavailable());
        }
        Ok(output)
    }

    pub fn new(
        config: DockerSandboxProfileConfig,
        service_root: DockerServiceRootPolicy,
        service_instance: String,
        generation: BackendGeneration,
        environment_provider_digest: SecurityDigest,
        transport: Arc<T>,
    ) -> Self {
        Self {
            config,
            service_root,
            service_instance,
            generation,
            environment_provider_digest,
            transport,
        }
    }
    pub async fn invoke(
        &self,
        operation: DockerOperation,
    ) -> Result<DockerCommandOutput, SandboxRuntimeError> {
        let output = self.invoke_raw(operation).await?;
        if output.exit_code != 0 {
            return Err(backend_unavailable());
        }
        Ok(output)
    }

    async fn invoke_raw(
        &self,
        operation: DockerOperation,
    ) -> Result<DockerCommandOutput, SandboxRuntimeError> {
        let parent = std::env::vars().collect::<BTreeMap<_, _>>();
        reject_hostile_docker_environment(&parent).map_err(|_| backend_unavailable())?;
        let _cli_guard = lock_cli_for_invocation(&self.config)?;
        let cli_identity = verify_cli_file_identity(&self.config)?;
        let cli_authority = verify_cli_authority(&self.config)?;
        let endpoint_before = verify_local_endpoint_identity(&self.config)?;
        let control_dir = self.service_root.root.join("docker-control-config");
        let control_identity = ensure_empty_control_directory(&control_dir, &self.service_root)?;
        let invocation = build_docker_invocation(&self.config, &control_dir, operation)?;
        let output = self
            .transport
            .output(invocation)
            .await
            .map_err(|_| backend_unavailable())?;
        let endpoint_after = verify_local_endpoint_identity(&self.config)?;
        if endpoint_before != endpoint_after
            || verify_cli_file_identity(&self.config)? != cli_identity
            || verify_cli_authority(&self.config)? != cli_authority
            || ensure_empty_control_directory(&control_dir, &self.service_root)? != control_identity
        {
            return Err(backend_unavailable());
        }
        Ok(output)
    }

    async fn invoke_prebuilt_raw(
        &self,
        invocation: DockerInvocation,
    ) -> Result<DockerCommandOutput, SandboxRuntimeError> {
        let control_dir = self.service_root.root.join("docker-control-config");
        let control_dir_text = control_dir.to_string_lossy().into_owned();
        let expected_prefix = [
            "--host",
            self.config.control.endpoint.as_str(),
            "--config",
            control_dir_text.as_str(),
            "create",
        ];
        if invocation.program() != Path::new(&self.config.control.cli_path)
            || invocation.argv().len() < expected_prefix.len()
            || !invocation
                .argv()
                .iter()
                .take(expected_prefix.len())
                .map(String::as_str)
                .eq(expected_prefix)
            || invocation.environment() != &sanitized_platform_environment()
            || !invocation.env_clear()
        {
            return Err(backend_unavailable());
        }
        let parent = std::env::vars().collect::<BTreeMap<_, _>>();
        reject_hostile_docker_environment(&parent).map_err(|_| backend_unavailable())?;
        let _cli_guard = lock_cli_for_invocation(&self.config)?;
        let cli_identity = verify_cli_file_identity(&self.config)?;
        let cli_authority = verify_cli_authority(&self.config)?;
        let endpoint_before = verify_local_endpoint_identity(&self.config)?;
        let control_identity = ensure_empty_control_directory(&control_dir, &self.service_root)?;
        let output = self
            .transport
            .output(invocation)
            .await
            .map_err(|_| backend_unavailable())?;
        if verify_local_endpoint_identity(&self.config)? != endpoint_before
            || verify_cli_file_identity(&self.config)? != cli_identity
            || verify_cli_authority(&self.config)? != cli_authority
            || ensure_empty_control_directory(&control_dir, &self.service_root)? != control_identity
        {
            return Err(backend_unavailable());
        }
        Ok(output)
    }

    async fn spawn_prebuilt_start(
        &self,
        invocation: DockerInvocation,
    ) -> Result<Box<dyn DockerAttachedProcess>, SandboxRuntimeError> {
        let control_dir = self.service_root.root.join("docker-control-config");
        let control_dir_text = control_dir.to_string_lossy().into_owned();
        let expected_prefix = [
            "--host",
            self.config.control.endpoint.as_str(),
            "--config",
            control_dir_text.as_str(),
            "start",
            "--attach",
            "--interactive",
        ];
        if invocation.program() != Path::new(&self.config.control.cli_path)
            || invocation.argv().len() != expected_prefix.len() + 1
            || !invocation
                .argv()
                .iter()
                .take(expected_prefix.len())
                .map(String::as_str)
                .eq(expected_prefix)
            || validate_container_id(&invocation.argv()[expected_prefix.len()]).is_err()
            || invocation.environment() != &sanitized_platform_environment()
            || !invocation.env_clear()
        {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::StartAmbiguous,
            ));
        }
        let parent = std::env::vars().collect::<BTreeMap<_, _>>();
        reject_hostile_docker_environment(&parent).map_err(|_| backend_unavailable())?;
        let _cli_guard = lock_cli_for_invocation(&self.config)?;
        let cli_identity = verify_cli_file_identity(&self.config)?;
        let cli_authority = verify_cli_authority(&self.config)?;
        let endpoint_before = verify_local_endpoint_identity(&self.config)?;
        let control_identity = ensure_empty_control_directory(&control_dir, &self.service_root)?;
        let mut attached = self
            .transport
            .spawn_attached(invocation)
            .await
            .map_err(|_| SandboxRuntimeError::from_code(SandboxErrorCode::StartAmbiguous))?;
        if verify_local_endpoint_identity(&self.config)? != endpoint_before
            || verify_cli_file_identity(&self.config)? != cli_identity
            || verify_cli_authority(&self.config)? != cli_authority
            || ensure_empty_control_directory(&control_dir, &self.service_root)? != control_identity
        {
            let _ = attached.kill().await;
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::StartAmbiguous,
            ));
        }
        Ok(attached)
    }
    pub(crate) async fn inspect_engine(&self) -> Result<DockerVersionIdentity, SandboxRuntimeError> {
        let version = self.invoke(DockerOperation::Version).await?;
        let mut version = parse_docker_version_identity(&version.stdout)?;
        version.storage_driver =
            parse_docker_info_storage_driver(&self.invoke(DockerOperation::Info).await?.stdout)?;
        if !self
            .config
            .control
            .allowed_cli_versions
            .contains(&version.client_version)
            || !self
                .config
                .control
                .allowed_cli_versions
                .contains(&version.server_version)
        {
            return Err(backend_unavailable());
        }
        Ok(version)
    }

    pub(crate) async fn inspect_pinned_image(
        &self,
    ) -> Result<(DockerImageIdentity, Vec<u8>), SandboxRuntimeError> {
        let image = self.invoke_raw(DockerOperation::ImageInspect).await?;
        if image.exit_code != 0 {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::ImageUnavailable,
            ));
        }
        let manifest = read_stable_path(
            Path::new(&self.config.image_identity.metadata_path),
            64 * 1024,
        )?;
        let image_identity = parse_docker_image_identity(&image.stdout, &manifest, &self.config)?;
        Ok((image_identity, manifest))
    }

    pub async fn probe(
        &self,
        required: &CapabilitySet,
    ) -> Result<SandboxAttestation, SandboxRuntimeError> {
        let version = self.inspect_engine().await?;
        let (image_identity, manifest) = self.inspect_pinned_image().await?;
        let canary_identity = super::DockerCreateRecoveryIdentity::canary(
            &self.service_instance,
            self.generation.value(),
            uuid::Uuid::new_v4(),
        )
        .map_err(|_| backend_unavailable())?;
        let canary = create_verified_docker_canary(&self.config, &canary_identity, self).await?;
        self.invoke(DockerOperation::Version).await?;
        let supported_controls = docker_adapter_supported_controls(&canary);
        if !supported_controls.is_superset(required) {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::CapabilityMismatch,
            ));
        }
        let cli_digest = verify_cli_file_identity(&self.config)?;
        let cli_authority = verify_cli_authority(&self.config)?;
        let cli_policy = docker_cli_policy_digest(&self.config.control)?;
        let endpoint_digest = verify_local_endpoint_identity(&self.config)?;
        let service_root_authority =
            verify_service_path_chain(&self.service_root.root, &self.service_root)?;
        let control_root_authority = ensure_empty_control_directory(
            &self.service_root.root.join("docker-control-config"),
            &self.service_root,
        )?;
        let manifest_digest = format!("sha256:{:x}", Sha256::digest(&manifest));
        let findings = vec![
            finding("docker.cli", cli_digest.as_str())?,
            digest_finding("docker.cli.authority", cli_authority)?,
            digest_finding("docker.cli.policy", cli_policy)?,
            digest_finding("docker.endpoint", endpoint_digest)?,
            digest_finding("docker.service_root.authority", service_root_authority)?,
            finding(
                "docker.engine",
                &format!(
                    "{}:{}:{}:{}",
                    version.server_version,
                    version.server_api_version,
                    version.platform(),
                    version.storage_driver
                ),
            )?,
            finding(
                "docker.environment_provider",
                self.environment_provider_digest.as_str(),
            )?,
            finding("docker.image.config", &image_identity.image_id)?,
            finding("docker.image.manifest", &image_identity.repository_digest)?,
            finding("docker.image.platform", &image_identity.platform)?,
            finding("docker.image.identity_manifest", &manifest_digest)?,
            digest_finding("docker.control_config_root", control_root_authority)?,
        ];
        SandboxAttestation::new(
            zen_agent_domain::BackendKind::Docker,
            format!("docker-{}", version.server_version),
            supported_controls,
            Some(
                SecurityDigest::parse(self.config.image_identity.manifest_digest.clone())
                    .map_err(|_| image_stale())?,
            ),
            self.generation,
            findings,
        )
        .map_err(|_| backend_unavailable())
    }
}

#[async_trait]
impl<T: DockerCliTransport> DockerCanaryControl for DockerControlPlane<T> {
    async fn create_canary(
        &self,
        identity: &super::DockerCreateRecoveryIdentity,
    ) -> Result<DockerCommandOutput, SandboxRuntimeError> {
        self.invoke_raw(DockerOperation::CanaryCreate(identity.clone()))
            .await
    }

    async fn inspect_canary(
        &self,
        container_id: &str,
    ) -> Result<DockerCommandOutput, SandboxRuntimeError> {
        self.invoke_raw(DockerOperation::ContainerInspect(container_id.to_owned()))
            .await
    }
}

#[async_trait]
impl<T: DockerCliTransport> DockerPrepareControl for DockerControlPlane<T> {
    async fn create(
        &self,
        invocation: DockerInvocation,
    ) -> Result<DockerCommandOutput, SandboxRuntimeError> {
        self.invoke_prebuilt_raw(invocation).await
    }

    async fn inspect(
        &self,
        container_id: &str,
    ) -> Result<DockerCommandOutput, SandboxRuntimeError> {
        self.invoke(DockerOperation::PreparedContainerInspect(
            container_id.to_owned(),
        ))
        .await
    }

    async fn discover_create(
        &self,
        identity: &super::DockerCreateRecoveryIdentity,
    ) -> Result<Vec<DockerReconcileObservation>, SandboxRuntimeError> {
        let output = self
            .invoke(DockerOperation::DiscoverCreate(identity.clone()))
            .await?;
        let ids = super::parse_docker_create_discovery_ids(&output.stdout)?;
        let mut observations = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(observation) = <Self as DockerRecoveryControl>::observe(self, &id).await? {
                observations.push(observation);
            }
        }
        Ok(observations)
    }

    async fn remove(&self, container_id: &str) -> Result<(), SandboxRuntimeError> {
        self.invoke(DockerOperation::Remove(container_id.to_owned()))
            .await
            .map(|_| ())
    }

    async fn verify_absent(&self, container_id: &str) -> Result<bool, SandboxRuntimeError> {
        <Self as DockerRecoveryControl>::verify_absent(self, container_id).await
    }
}

#[async_trait]
impl<T: DockerCliTransport> DockerLifecycleControl for DockerControlPlane<T> {
    async fn revalidate(
        &self,
        profile: &DockerSandboxProfileConfig,
        prepared: &DockerPreparedLease,
    ) -> Result<(), SandboxRuntimeError> {
        if profile != &self.config {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::ExecutionPlanStale,
            ));
        }
        let image = self.invoke_raw(DockerOperation::ImageInspect).await?;
        if image.exit_code != 0 {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::ImageUnavailable,
            ));
        }
        let manifest = read_stable_path(
            Path::new(&self.config.image_identity.metadata_path),
            64 * 1024,
        )?;
        parse_docker_image_identity(&image.stdout, &manifest, &self.config)?;
        let inspected = self
            .invoke(DockerOperation::PreparedContainerInspect(
                prepared.container_id().to_owned(),
            ))
            .await?;
        super::verify_docker_prepared_inspect(
            &inspected.stdout,
            prepared.container_id(),
            &self.config,
            prepared.spec_input(),
        )
        .map(|_| ())
    }

    async fn start(
        &self,
        invocation: DockerInvocation,
    ) -> Result<Box<dyn DockerAttachedProcess>, SandboxRuntimeError> {
        self.spawn_prebuilt_start(invocation).await
    }

    async fn remove(&self, container_id: &str) -> Result<(), SandboxRuntimeError> {
        self.invoke(DockerOperation::Remove(container_id.to_owned()))
            .await
            .map(|_| ())
    }
}

#[async_trait]
impl<T: DockerCliTransport> DockerRecoveryControl for DockerControlPlane<T> {
    async fn observe(
        &self,
        container_id: &str,
    ) -> Result<Option<DockerReconcileObservation>, SandboxRuntimeError> {
        let output = self
            .invoke_raw(DockerOperation::ReconcileContainerInspect(
                container_id.to_owned(),
            ))
            .await?;
        if docker_container_is_absent(&output, container_id) {
            return Ok(None);
        }
        if output.exit_code != 0 {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::ReconcileFailed,
            ));
        }
        parse_docker_reconcile_observation(&output.stdout).map(Some)
    }

    async fn remove(&self, container_id: &str) -> Result<(), SandboxRuntimeError> {
        self.invoke(DockerOperation::Remove(container_id.to_owned()))
            .await
            .map(|_| ())
    }

    async fn verify_absent(&self, container_id: &str) -> Result<bool, SandboxRuntimeError> {
        let output = self
            .invoke_raw(DockerOperation::ReconcileContainerInspect(
                container_id.to_owned(),
            ))
            .await?;
        if docker_container_is_absent(&output, container_id) {
            return Ok(true);
        }
        if output.exit_code != 0 {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::ReconcileFailed,
            ));
        }
        Ok(false)
    }

    async fn discover(&self, service_instance: &str) -> Result<Vec<String>, SandboxRuntimeError> {
        let output = self
            .invoke(DockerOperation::DiscoverOwned(service_instance.to_owned()))
            .await?;
        parse_docker_discovery_ids(&output.stdout)
    }

    async fn cleanup_local_artifacts(
        &self,
        request: &zen_agent_domain::ReconcileRequest,
    ) -> Result<(), SandboxRuntimeError> {
        super::DockerSnapshotStore::new(
            self.service_root.clone(),
            self.config.snapshot_max_entries,
        )?
        .discard_reconciled_execution(request.execution_id())
    }
}

#[async_trait]
impl<T: DockerCliTransport> DockerSuccessfulOutputControl for DockerControlPlane<T> {
    async fn copy_output(&self, container_id: &str) -> Result<Vec<u8>, SandboxRuntimeError> {
        self.invoke(DockerOperation::CopyOutput(container_id.to_owned()))
            .await
            .map(|output| output.stdout)
    }

    async fn remove(&self, container_id: &str) -> Result<(), SandboxRuntimeError> {
        self.invoke(DockerOperation::Remove(container_id.to_owned()))
            .await
            .map(|_| ())
    }

    async fn verify_absent(&self, container_id: &str) -> Result<bool, SandboxRuntimeError> {
        <Self as DockerRecoveryControl>::verify_absent(self, container_id).await
    }
}

fn ensure_empty_control_directory(
    path: &Path,
    service_root: &DockerServiceRootPolicy,
) -> Result<SecurityDigest, SandboxRuntimeError> {
    if !path.exists() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            std::fs::DirBuilder::new()
                .mode(0o700)
                .create(path)
                .map_err(|_| backend_unavailable())?;
        }
        #[cfg(windows)]
        std::fs::create_dir(path).map_err(|_| backend_unavailable())?;
    }
    let metadata = std::fs::symlink_metadata(path).map_err(|_| backend_unavailable())?;
    let canonical = std::fs::canonicalize(path).map_err(|_| backend_unavailable())?;
    if !metadata.is_dir()
        || metadata.file_type().is_symlink()
        || canonical.parent() != Some(service_root.root.as_path())
        || std::fs::read_dir(&canonical)
            .map_err(|_| backend_unavailable())?
            .next()
            .is_some()
    {
        return Err(backend_unavailable());
    }
    verify_service_path_chain(&canonical, service_root)
}

fn finding(code: &str, value: &str) -> Result<BackendFinding, SandboxRuntimeError> {
    let digest = SecurityDigest::parse(format!("sha256:{:x}", Sha256::digest(value.as_bytes())))
        .map_err(|_| backend_unavailable())?;
    BackendFinding::new(code, digest).map_err(|_| backend_unavailable())
}

fn digest_finding(
    code: &str,
    value_digest: SecurityDigest,
) -> Result<BackendFinding, SandboxRuntimeError> {
    BackendFinding::new(code, value_digest).map_err(|_| backend_unavailable())
}

fn docker_cli_policy_digest(
    policy: &DockerControlProfileConfig,
) -> Result<SecurityDigest, SandboxRuntimeError> {
    let mut hasher = Sha256::new();
    hasher.update(b"zen-agent-docker-cli-policy-v1\0");
    update_cli_policy_value(&mut hasher, "cli_path", &policy.cli_path);
    update_cli_policy_value(&mut hasher, "cli_trust_root", &policy.cli_trust_root);
    update_cli_policy_set(
        &mut hasher,
        "allowed_cli_owners",
        &policy.allowed_cli_owners,
    );
    update_cli_policy_set(
        &mut hasher,
        "allowed_cli_write_principals",
        &policy.allowed_cli_write_principals,
    );
    update_cli_policy_set(
        &mut hasher,
        "allowed_cli_versions",
        &policy.allowed_cli_versions,
    );
    update_cli_policy_value(
        &mut hasher,
        "cli_sha256",
        policy.cli_sha256.as_deref().unwrap_or("<none>"),
    );
    SecurityDigest::parse(format!("sha256:{:x}", hasher.finalize()))
        .map_err(|_| backend_unavailable())
}

fn update_cli_policy_set(hasher: &mut Sha256, label: &str, values: &BTreeSet<String>) {
    update_cli_policy_value(hasher, &format!("{label}.count"), &values.len().to_string());
    for value in values {
        update_cli_policy_value(hasher, label, value);
    }
}

fn update_cli_policy_value(hasher: &mut Sha256, label: &str, value: &str) {
    hasher.update((label.len() as u64).to_be_bytes());
    hasher.update(label.as_bytes());
    hasher.update((value.len() as u64).to_be_bytes());
    hasher.update(value.as_bytes());
}

fn backend_unavailable() -> SandboxRuntimeError {
    SandboxRuntimeError::from_code(SandboxErrorCode::BackendUnavailable)
}
fn image_stale() -> SandboxRuntimeError {
    SandboxRuntimeError::from_code(SandboxErrorCode::ImageStale)
}

impl From<DockerTransportError> for SandboxRuntimeError {
    fn from(_: DockerTransportError) -> Self {
        backend_unavailable()
    }
}

#[cfg(all(test, windows))]
mod windows_authority_regression {
    use super::*;
    use std::collections::BTreeSet;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
    use windows_sys::Win32::Security::{SetFileSecurityW, DACL_SECURITY_INFORMATION};

    fn set_acl(path: &Path, sddl: &str) {
        let sddl = sddl.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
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
        let path = path
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>();
        let result =
            unsafe { SetFileSecurityW(path.as_ptr(), DACL_SECURITY_INFORMATION, descriptor) };
        unsafe {
            LocalFree(descriptor.cast());
        }
        assert_ne!(result, 0);
    }

    #[test]
    fn windows_authority_real_dacl_classifies_every_mutation_right_and_readonly_ace() {
        let temp = tempfile::tempdir().unwrap();
        let (owner, _) = discover_windows_path_authority(temp.path()).unwrap();
        let policy = DockerServiceRootPolicy {
            root: temp.path().to_owned(),
            service_identity: owner.clone(),
            allowed_write_principals: [owner.clone()].into(),
        };
        // Each ACE is installed on actual NTFS objects. Everyone is deliberately untrusted.
        for directory in [false, true] {
            let object = temp
                .path()
                .join(if directory { "directory" } else { "cli.exe" });
            if directory {
                std::fs::create_dir(&object).unwrap();
            } else {
                std::fs::write(&object, b"fixed cli identity").unwrap();
            }
            for right in [
                0x1000_0000_u32,
                0x4000_0000,
                0x0001_0000,
                0x40,
                0x2,
                0x4,
                0x10,
                0x100,
                0x0004_0000,
                0x0008_0000,
            ] {
                set_acl(
                    &object,
                    &format!("D:P(A;;FA;;;{owner})(A;;0x{right:08x};;;WD)"),
                );
                assert!(
                    verify_windows_path_authority(&object, &policy).is_err(),
                    "mutation ACE {right:08x} on directory={directory} was accepted"
                );
            }
            for right in [
                0x8000_0000_u32,
                0x0012_0089,
                0x0002_0000,
                0x0010_0000,
                0x1,
                0x8,
                0x20,
                0x80,
            ] {
                set_acl(
                    &object,
                    &format!("D:P(A;;FA;;;{owner})(A;;0x{right:08x};;;WD)"),
                );
                assert!(
                    verify_windows_path_authority(&object, &policy).is_ok(),
                    "read-only ACE {right:08x} on directory={directory} was rejected"
                );
            }
        }
    }

    #[test]
    fn windows_authority_root_requires_protected_dacl() {
        let temp = tempfile::tempdir().unwrap();
        let (owner, _) = discover_windows_path_authority(temp.path()).unwrap();
        let policy = DockerServiceRootPolicy {
            root: temp.path().to_owned(),
            service_identity: owner.clone(),
            allowed_write_principals: [owner.clone()].into(),
        };
        set_acl(temp.path(), &format!("D:(A;;FA;;;{owner})"));
        assert!(verify_windows_path_authority(temp.path(), &policy).is_err());
        set_acl(temp.path(), &format!("D:P(A;;FA;;;{owner})"));
        assert!(verify_windows_path_authority(temp.path(), &policy).is_ok());
    }

    #[test]
    fn windows_service_path_chain_rejects_writable_intermediate_directory() {
        let temp = tempfile::tempdir().unwrap();
        let (owner, _) = discover_windows_path_authority(temp.path()).unwrap();
        set_acl(temp.path(), &format!("D:P(A;OICI;FA;;;{owner})"));
        let parent = temp.path().join("controlled");
        let leaf = parent.join("identity.json");
        std::fs::create_dir(&parent).unwrap();
        std::fs::write(&leaf, b"{}").unwrap();
        let policy = DockerServiceRootPolicy {
            root: temp.path().to_owned(),
            service_identity: owner.clone(),
            allowed_write_principals: [owner.clone()].into(),
        };
        set_acl(&parent, &format!("D:P(A;OICI;FA;;;{owner})(A;;DC;;;WD)"));
        set_acl(&leaf, &format!("D:P(A;;FA;;;{owner})"));

        assert!(verify_windows_path_authority(&leaf, &policy).is_ok());
        assert!(verify_service_path_chain(&leaf, &policy).is_err());
    }

    #[test]
    fn windows_control_config_requires_safe_chain_and_remains_empty() {
        let temp = tempfile::tempdir().unwrap();
        let (owner, _) = discover_windows_path_authority(temp.path()).unwrap();
        set_acl(temp.path(), &format!("D:P(A;OICI;FA;;;{owner})"));
        let policy = DockerServiceRootPolicy {
            root: std::fs::canonicalize(temp.path()).unwrap(),
            service_identity: owner.clone(),
            allowed_write_principals: [owner.clone()].into(),
        };
        let control = policy.root.join("docker-control-config");
        let initial = ensure_empty_control_directory(&control, &policy).unwrap();
        assert_eq!(
            ensure_empty_control_directory(&control, &policy).unwrap(),
            initial
        );

        std::fs::write(control.join("config.json"), b"{}").unwrap();
        assert!(ensure_empty_control_directory(&control, &policy).is_err());
        std::fs::remove_file(control.join("config.json")).unwrap();
        set_acl(&control, &format!("D:P(A;OICI;FA;;;{owner})(A;;DC;;;WD)"));
        assert!(ensure_empty_control_directory(&control, &policy).is_err());
    }

    #[test]
    fn windows_cli_guard_blocks_name_replacement_until_spawn_returns() {
        let temp = tempfile::tempdir().unwrap();
        let cli = temp.path().join("docker.exe");
        let replacement = temp.path().join("replacement.exe");
        std::fs::write(&cli, b"trusted").unwrap();
        std::fs::write(&replacement, b"replacement").unwrap();
        let guard = open_regular_file_no_follow(&cli).unwrap();

        assert!(std::fs::remove_file(&cli).is_err());
        drop(guard);
        std::fs::remove_file(&cli).unwrap();
        std::fs::rename(&replacement, &cli).unwrap();
    }

    #[test]
    fn windows_cli_authority_uses_its_operator_anchor_not_the_service_root() {
        let cli_root = tempfile::tempdir().unwrap();
        let unrelated_service_root = tempfile::tempdir().unwrap();
        let (owner, _) = discover_windows_path_authority(cli_root.path()).unwrap();
        set_acl(cli_root.path(), &format!("D:P(A;OICI;FA;;;{owner})"));
        let cli = cli_root.path().join("docker.exe");
        std::fs::write(&cli, b"trusted cli").unwrap();
        set_acl(&cli, &format!("D:P(A;;FA;;;{owner})"));
        let owners = BTreeSet::from([owner.clone()]);
        let writers = BTreeSet::from([owner.clone()]);

        assert!(verify_cli_path_chain(&cli, cli_root.path(), &owners, &writers).is_ok());
        assert!(
            verify_cli_path_chain(&cli, unrelated_service_root.path(), &owners, &writers).is_err()
        );
        set_acl(
            cli_root.path(),
            &format!("D:P(A;OICI;FA;;;{owner})(A;;DC;;;WD)"),
        );
        assert!(verify_cli_path_chain(&cli, cli_root.path(), &owners, &writers).is_err());
    }

    #[test]
    fn windows_cli_guard_locks_every_component_below_the_trust_anchor() {
        let temp = tempfile::tempdir().unwrap();
        let anchor = temp.path().join("trusted-cli");
        let bin = anchor.join("bin");
        let cli = bin.join("docker.exe");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(&cli, b"trusted cli").unwrap();
        let replacement = temp.path().join("replacement");

        let guard = lock_cli_path_chain(&cli, &anchor).unwrap();
        assert!(std::fs::write(&cli, b"tampered cli").is_err());
        assert!(std::fs::rename(&anchor, &replacement).is_err());
        assert!(std::fs::rename(&bin, anchor.join("renamed-bin")).is_err());
        drop(guard);
        std::fs::rename(&anchor, &replacement).unwrap();
    }

    #[test]
    fn windows_cli_chain_rejects_an_original_reparse_component() {
        let temp = tempfile::tempdir().unwrap();
        let anchor = temp.path().join("trusted-cli");
        let real_bin = temp.path().join("real-bin");
        let linked_bin = anchor.join("bin");
        let cli = real_bin.join("docker.exe");
        std::fs::create_dir(&anchor).unwrap();
        std::fs::create_dir(&real_bin).unwrap();
        std::fs::write(&cli, b"trusted cli").unwrap();
        if std::os::windows::fs::symlink_dir(&real_bin, &linked_bin).is_err() {
            let output = std::process::Command::new("cmd.exe")
                .args(["/d", "/c", "mklink", "/J"])
                .arg(&linked_bin)
                .arg(&real_bin)
                .output()
                .expect("create Windows junction fixture");
            assert!(output.status.success(), "create Windows junction fixture");
        }
        let linked_cli = linked_bin.join("docker.exe");
        let owners = BTreeSet::from(["unused".to_owned()]);

        assert!(verify_cli_path_chain(&linked_cli, &anchor, &owners, &owners).is_err());
        assert!(lock_cli_path_chain(&linked_cli, &anchor).is_err());
    }
}

#[cfg(all(test, unix))]
mod unix_cli_path_regression {
    use super::*;

    #[test]
    fn unix_cli_chain_rejects_an_original_symlink_component() {
        let temp = tempfile::tempdir().unwrap();
        let anchor = temp.path().join("trusted-cli");
        let real_bin = temp.path().join("real-bin");
        let linked_bin = anchor.join("bin");
        let cli = real_bin.join("docker");
        std::fs::create_dir(&anchor).unwrap();
        std::fs::create_dir(&real_bin).unwrap();
        std::fs::write(&cli, b"trusted cli").unwrap();
        std::os::unix::fs::symlink(&real_bin, &linked_bin).unwrap();
        let owners = BTreeSet::from(["unused".to_owned()]);

        assert!(
            verify_cli_path_chain(&linked_bin.join("docker"), &anchor, &owners, &owners).is_err()
        );
        assert!(lock_cli_path_chain(&linked_bin.join("docker"), &anchor).is_err());
    }
}

#[cfg(test)]
mod cli_policy_digest_regression {
    use super::*;
    use zen_agent_core::DockerControlProfileConfig;

    fn policy() -> DockerControlProfileConfig {
        DockerControlProfileConfig {
            cli_path: "/trusted/bin/docker".to_owned(),
            cli_trust_root: "/trusted".to_owned(),
            allowed_cli_owners: BTreeSet::from(["owner-a".to_owned()]),
            allowed_cli_write_principals: BTreeSet::from(["writer-a".to_owned()]),
            allowed_cli_versions: BTreeSet::from(["27.3.1".to_owned()]),
            cli_sha256: Some("a".repeat(64)),
            endpoint: "unix:///var/run/docker.sock".to_owned(),
            allowed_endpoint_owners: BTreeSet::from(["0:0:0660".to_owned()]),
            windows_pipe_servers: Vec::new(),
            control_timeout_seconds: 15,
        }
    }

    #[test]
    fn cli_policy_digest_binds_every_cli_authority_input() {
        type PolicyMutation = Box<dyn Fn(&mut DockerControlProfileConfig)>;

        let baseline = docker_cli_policy_digest(&policy()).unwrap();
        let mutations: Vec<PolicyMutation> = vec![
            Box::new(|value| value.cli_path.push_str("-other")),
            Box::new(|value| value.cli_trust_root.push_str("-other")),
            Box::new(|value| {
                value.allowed_cli_owners.insert("owner-b".to_owned());
            }),
            Box::new(|value| {
                value
                    .allowed_cli_write_principals
                    .insert("writer-b".to_owned());
            }),
            Box::new(|value| {
                value.allowed_cli_versions.insert("28.0.0".to_owned());
            }),
            Box::new(|value| value.cli_sha256 = Some("b".repeat(64))),
        ];

        for mutate in mutations {
            let mut changed = policy();
            mutate(&mut changed);
            assert_ne!(docker_cli_policy_digest(&changed).unwrap(), baseline);
        }
    }
}
