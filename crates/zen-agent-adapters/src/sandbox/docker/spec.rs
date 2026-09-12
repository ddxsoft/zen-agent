use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use zen_agent_core::DockerSandboxProfileConfig;
use zen_agent_domain::{ResourceLimits, SandboxErrorCode, SandboxRuntimeError, SecurityDigest};

use super::{control, DockerInvocation, DockerTransportError};

pub const INIT_PATH: &str = "/usr/local/bin/zen-agent-sandbox-init";

#[derive(Debug, Clone)]
pub struct DockerPreparedSpecInput {
    execution_id: String,
    lease_id: String,
    owner_token_digest: SecurityDigest,
    nonce_digest: SecurityDigest,
    plan_digest: SecurityDigest,
    generation: u64,
    service_instance: String,
    snapshot_root: PathBuf,
    bundle_root: PathBuf,
    control_root: PathBuf,
    allow_children: bool,
    resource_limits: Option<ResourceLimits>,
}

impl DockerPreparedSpecInput {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        execution_id: impl Into<String>,
        lease_id: impl Into<String>,
        owner_token_digest: SecurityDigest,
        nonce_digest: SecurityDigest,
        plan_digest: SecurityDigest,
        generation: u64,
        service_instance: impl Into<String>,
        snapshot_root: &Path,
        bundle_root: &Path,
        control_root: &Path,
        allow_children: bool,
    ) -> Result<Self, SandboxRuntimeError> {
        let execution_id = execution_id.into();
        let lease_id = lease_id.into();
        let service_instance = service_instance.into();
        if uuid::Uuid::parse_str(&execution_id).is_err()
            || uuid::Uuid::parse_str(&lease_id).is_err()
            || generation == 0
            || service_instance.is_empty()
            || service_instance.len() > 128
            || service_instance.chars().any(char::is_control)
            || !safe_mount_root(snapshot_root)
            || !safe_mount_root(bundle_root)
            || !bundle_root.starts_with(snapshot_root)
            || !safe_mount_root(control_root)
        {
            return Err(capability_mismatch());
        }
        for name in ["hosts", "hostname", "resolv.conf"] {
            let path = control_root.join(name);
            let metadata = std::fs::symlink_metadata(&path).map_err(|_| capability_mismatch())?;
            if !metadata.is_file() || metadata.file_type().is_symlink() {
                return Err(capability_mismatch());
            }
        }
        zen_agent_sandbox_init::WorkloadBundleManifest::load_and_verify(bundle_root)
            .map_err(|_| capability_mismatch())?;
        Ok(Self {
            execution_id,
            lease_id,
            owner_token_digest,
            nonce_digest,
            plan_digest,
            generation,
            service_instance,
            snapshot_root: snapshot_root.to_path_buf(),
            bundle_root: bundle_root.to_path_buf(),
            control_root: control_root.to_path_buf(),
            allow_children,
            resource_limits: None,
        })
    }

    pub fn with_resource_limits(
        mut self,
        resource_limits: ResourceLimits,
    ) -> Result<Self, SandboxRuntimeError> {
        if !self.allow_children && resource_limits.pids() < 2 {
            return Err(capability_mismatch());
        }
        self.resource_limits = Some(resource_limits);
        Ok(self)
    }

    pub fn labels(&self) -> BTreeMap<String, String> {
        BTreeMap::from([
            ("io.zen-agent.schema".to_owned(), "v0.20.0-m2".to_owned()),
            (
                "io.zen-agent.execution".to_owned(),
                self.execution_id.clone(),
            ),
            ("io.zen-agent.lease".to_owned(), self.lease_id.clone()),
            (
                "io.zen-agent.owner".to_owned(),
                self.owner_token_digest.as_str().to_owned(),
            ),
            (
                "io.zen-agent.nonce".to_owned(),
                self.nonce_digest.as_str().to_owned(),
            ),
            (
                "io.zen-agent.plan".to_owned(),
                self.plan_digest.as_str().to_owned(),
            ),
            (
                "io.zen-agent.generation".to_owned(),
                self.generation.to_string(),
            ),
            (
                "io.zen-agent.service".to_owned(),
                self.service_instance.clone(),
            ),
        ])
    }

    pub(crate) fn snapshot_root(&self) -> &Path {
        &self.snapshot_root
    }
    pub(crate) fn control_root(&self) -> &Path {
        &self.control_root
    }
    pub(crate) fn bundle_root(&self) -> &Path {
        &self.bundle_root
    }
    pub(crate) const fn allow_children(&self) -> bool {
        self.allow_children
    }

    pub(crate) fn resource_limits(&self) -> Option<&ResourceLimits> {
        self.resource_limits.as_ref()
    }
}

pub fn build_docker_create_invocation(
    config: &DockerSandboxProfileConfig,
    docker_config_root: &Path,
    input: &DockerPreparedSpecInput,
) -> Result<DockerInvocation, DockerTransportError> {
    if !docker_config_root.is_absolute() {
        return Err(DockerTransportError::InvalidInvocation);
    }
    let limits = input
        .resource_limits()
        .ok_or(DockerTransportError::InvalidInvocation)?;
    let mib = |value: u64| value.checked_mul(1024 * 1024);
    let within_profile = limits.cpu_millis() <= config.cpu_millis
        && limits.memory_bytes() <= mib(config.memory_mb).unwrap_or(0)
        && limits.pids() <= config.pids_limit
        && limits.tmpfs_bytes() <= mib(config.tmpfs_mb).unwrap_or(0)
        && limits.writable_layer_bytes() <= mib(config.writable_layer_mb).unwrap_or(0)
        && limits.scratch_bytes() <= mib(config.scratch_mb).unwrap_or(0)
        && limits.output_root_bytes() <= mib(config.output_mb).unwrap_or(0)
        && limits.max_input_bytes() <= config.max_input_bytes
        && limits.max_output_bytes() <= config.max_output_bytes;
    if !within_profile {
        return Err(DockerTransportError::InvalidInvocation);
    }
    let pids = if input.allow_children {
        limits.pids()
    } else {
        2
    };
    let mut argv = vec![
        "--host".to_owned(),
        config.control.endpoint.clone(),
        "--config".to_owned(),
        docker_config_root.to_string_lossy().into_owned(),
        "create".to_owned(),
        "--pull=never".to_owned(),
        "--interactive".to_owned(),
        "--network=none".to_owned(),
        "--read-only".to_owned(),
        "--no-healthcheck".to_owned(),
        "--cap-drop=ALL".to_owned(),
        "--security-opt=no-new-privileges".to_owned(),
        "--ipc=none".to_owned(),
        format!(
            "--user={}:{}",
            config.container_identity.uid, config.container_identity.gid
        ),
        format!("--pids-limit={pids}"),
        format!("--memory={}", limits.memory_bytes()),
        format!("--memory-swap={}", limits.memory_bytes()),
        format!("--cpus={:.3}", f64::from(limits.cpu_millis()) / 1000.0),
        format!(
            "--tmpfs=/tmp:rw,noexec,nosuid,nodev,size={},nr_inodes={}",
            limits.tmpfs_bytes(),
            config.inode_limits.tmpfs
        ),
        format!(
            "--tmpfs=/scratch:rw,noexec,nosuid,nodev,size={},nr_inodes={}",
            limits.scratch_bytes(),
            config.inode_limits.scratch
        ),
        format!(
            "--tmpfs=/output:rw,noexec,nosuid,nodev,size={},nr_inodes={}",
            limits.output_root_bytes(),
            config.inode_limits.output
        ),
        bind_mount(&input.snapshot_root, "/workspace")?,
        bind_mount(&input.bundle_root, "/.zen-bundle")?,
        bind_mount(&input.control_root.join("hosts"), "/etc/hosts")?,
        bind_mount(&input.control_root.join("hostname"), "/etc/hostname")?,
        bind_mount(&input.control_root.join("resolv.conf"), "/etc/resolv.conf")?,
        format!("--entrypoint={INIT_PATH}"),
    ];
    for (name, value) in input.labels() {
        argv.push(format!("--label={name}={value}"));
    }
    argv.extend([
        config.image.clone(),
        "--protocol".to_owned(),
        "v1".to_owned(),
    ]);
    DockerInvocation::new(
        PathBuf::from(&config.control.cli_path),
        argv,
        control::sanitized_platform_environment(),
        Vec::new(),
        Duration::from_secs(config.control.control_timeout_seconds),
        1024 * 1024,
    )
}

fn bind_mount(source: &Path, target: &str) -> Result<String, DockerTransportError> {
    let source = source.to_string_lossy();
    if source.contains([',', '\n', '\r'])
        || !source.starts_with(|c: char| c.is_ascii_alphabetic() || c == '/' || c == '\\')
    {
        return Err(DockerTransportError::InvalidInvocation);
    }
    Ok(format!(
        "--mount=type=bind,source={source},target={target},readonly"
    ))
}

fn safe_mount_root(path: &Path) -> bool {
    path.is_absolute() && !path.to_string_lossy().contains([',', '\n', '\r'])
}

fn capability_mismatch() -> SandboxRuntimeError {
    SandboxRuntimeError::from_code(SandboxErrorCode::CapabilityMismatch)
}
