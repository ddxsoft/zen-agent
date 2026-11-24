use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};
use zen_agent_core::DockerSandboxProfileConfig;
use zen_agent_domain::{ResourceLimits, SandboxErrorCode, SandboxRuntimeError, SecurityDigest};

use super::{control, DockerInvocation, DockerTransportError};

pub const INIT_PATH: &str = "/usr/local/bin/zen-agent-sandbox-init";

/// Closed one-shot containers run the sandbox init and one workload process.
/// A pids cgroup limit of 2 rejects that fork, so the init exits before it
/// writes a protocol frame.
pub(crate) const CLOSED_PROCESS_PIDS_LIMIT: u32 = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockerCreateRecoveryIdentity {
    name: String,
    expected_labels: BTreeMap<String, String>,
}

impl DockerCreateRecoveryIdentity {
    pub fn prepared(input: &DockerPreparedSpecInput) -> Result<Self, DockerTransportError> {
        let generation = input.generation.to_string();
        let canonical = [
            "prepared",
            input.service_instance.as_str(),
            input.execution_id.as_str(),
            input.lease_id.as_str(),
            generation.as_str(),
        ]
        .join("\0");
        let encoded = format!("{:x}", Sha256::digest(canonical.as_bytes()));
        let name = format!("zen-m2-{}", &encoded[..40]);
        if name.len() > 63
            || !name.chars().all(|character| {
                character.is_ascii_lowercase() || character.is_ascii_digit() || character == '-'
            })
        {
            return Err(DockerTransportError::InvalidInvocation);
        }
        Ok(Self {
            name,
            expected_labels: input.labels(),
        })
    }

    pub fn canary(
        service_instance: &str,
        generation: u64,
        probe_nonce: uuid::Uuid,
    ) -> Result<Self, DockerTransportError> {
        if service_instance.is_empty()
            || service_instance.len() > 128
            || service_instance.chars().any(char::is_control)
            || generation == 0
            || probe_nonce.is_nil()
        {
            return Err(DockerTransportError::InvalidInvocation);
        }
        let generation = generation.to_string();
        let probe_nonce = probe_nonce.to_string();
        let canonical = [
            "canary",
            service_instance,
            generation.as_str(),
            probe_nonce.as_str(),
        ]
        .join("\0");
        let encoded = format!("{:x}", Sha256::digest(canonical.as_bytes()));
        Ok(Self {
            name: format!("zen-m2-{}", &encoded[..40]),
            expected_labels: BTreeMap::from([
                ("io.zen-agent.schema".to_owned(), "v0.20.0-m2".to_owned()),
                (
                    "io.zen-agent.service".to_owned(),
                    service_instance.to_owned(),
                ),
                ("io.zen-agent.generation".to_owned(), generation),
                ("io.zen-agent.kind".to_owned(), "canary".to_owned()),
                ("io.zen-agent.probe".to_owned(), probe_nonce),
            ]),
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn expected_labels(&self) -> &BTreeMap<String, String> {
        &self.expected_labels
    }

    pub fn matches(&self, observation: &super::DockerReconcileObservation) -> bool {
        observation.labels() == &self.expected_labels
    }
}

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
    workspace_root: PathBuf,
    bundle_root: PathBuf,
    control_root: PathBuf,
    allow_children: bool,
    readonly_git: bool,
    document_render: bool,
    resource_limits: Option<ResourceLimits>,
    output_bind: Option<PathBuf>,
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
        zen_agent_sandbox_protocol::WorkloadBundleManifest::load_and_verify(bundle_root)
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
            workspace_root: snapshot_root.to_path_buf(),
            bundle_root: bundle_root.to_path_buf(),
            control_root: control_root.to_path_buf(),
            allow_children,
            readonly_git: false,
            document_render: false,
            resource_limits: None,
            output_bind: None,
        })
    }

    pub(crate) fn with_readonly_git_repository(
        mut self,
        repository: &Path,
    ) -> Result<Self, SandboxRuntimeError> {
        let canonical = std::fs::canonicalize(repository).map_err(|_| capability_mismatch())?;
        let root = std::fs::canonicalize(&self.snapshot_root).map_err(|_| capability_mismatch())?;
        let bundle = std::fs::canonicalize(&self.bundle_root).map_err(|_| capability_mismatch())?;
        if canonical == root
            || !canonical.starts_with(&root)
            || canonical.starts_with(&bundle)
            || bundle.starts_with(&canonical)
            || !safe_mount_root(&canonical)
        {
            return Err(capability_mismatch());
        }
        let metadata =
            std::fs::symlink_metadata(canonical.join(".git")).map_err(|_| capability_mismatch())?;
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            return Err(capability_mismatch());
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if metadata.file_attributes() & 0x400 != 0 {
                return Err(capability_mismatch());
            }
        }
        self.workspace_root = canonical;
        self.readonly_git = true;
        Ok(self)
    }

    pub(crate) fn with_document_input(mut self, input: &Path) -> Result<Self, SandboxRuntimeError> {
        let root = std::fs::canonicalize(&self.snapshot_root).map_err(|_| capability_mismatch())?;
        let canonical = std::fs::canonicalize(input).map_err(|_| capability_mismatch())?;
        if canonical != root.join("input") || !safe_mount_root(&canonical) {
            return Err(capability_mismatch());
        }
        let entries = std::fs::read_dir(&canonical)
            .map_err(|_| capability_mismatch())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| capability_mismatch())?;
        if entries.len() != 1 || entries[0].file_name() != "report.json" {
            return Err(capability_mismatch());
        }
        self.workspace_root = canonical;
        self.document_render = true;
        Ok(self)
    }
    pub(crate) fn workspace_target(&self) -> &'static str {
        if self.document_render {
            "/input"
        } else {
            "/workspace"
        }
    }

    /// Docker 28 `docker cp` reads the container rootfs and misses files written
    /// on a tmpfs. A private writable bind is what the export barrier can copy.
    pub fn with_output_bind(mut self, path: PathBuf) -> Result<Self, SandboxRuntimeError> {
        let metadata = std::fs::symlink_metadata(&path).map_err(|_| capability_mismatch())?;
        if !metadata.is_dir()
            || metadata.file_type().is_symlink()
            || !safe_mount_root(&path)
            || std::fs::read_dir(&path)
                .map_err(|_| capability_mismatch())?
                .next()
                .is_some()
        {
            return Err(capability_mismatch());
        }
        self.output_bind = Some(path);
        Ok(self)
    }

    pub fn with_resource_limits(
        mut self,
        resource_limits: ResourceLimits,
    ) -> Result<Self, SandboxRuntimeError> {
        if !self.allow_children && resource_limits.pids() < CLOSED_PROCESS_PIDS_LIMIT {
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

    pub fn recovery_identity(&self) -> Result<DockerCreateRecoveryIdentity, DockerTransportError> {
        DockerCreateRecoveryIdentity::prepared(self)
    }

    pub(crate) fn workspace_root(&self) -> &Path {
        &self.workspace_root
    }
    pub(crate) fn control_root(&self) -> &Path {
        &self.control_root
    }
    pub(crate) fn bundle_root(&self) -> &Path {
        &self.bundle_root
    }
    #[cfg(test)]
    pub(crate) const fn allow_children(&self) -> bool {
        self.allow_children
    }

    /// The fixed Git worker never forks. Its approved task budget also covers
    /// the init's blocking I/O threads, which count against the pids cgroup.
    /// Keep the legacy closed-process cap for other workload contracts.
    pub(crate) fn container_pids_limit(&self, limits: &ResourceLimits) -> u32 {
        if self.allow_children || self.readonly_git {
            limits.pids()
        } else {
            CLOSED_PROCESS_PIDS_LIMIT
        }
    }

    pub(crate) fn resource_limits(&self) -> Option<&ResourceLimits> {
        self.resource_limits.as_ref()
    }
    pub(crate) fn output_bind(&self) -> Option<&Path> {
        self.output_bind.as_deref()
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
    let pids = input.container_pids_limit(limits);
    let output_mount = if let Some(path) = input.output_bind() {
        bind_mount_writable(path, "/output")?
    } else {
        format!(
            "--tmpfs=/output:rw,noexec,nosuid,nodev,size={},nr_inodes={}",
            limits.output_root_bytes(),
            config.inode_limits.output
        )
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
        "--env=PATH=".to_owned(),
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
        output_mount,
        bind_mount(&input.workspace_root, input.workspace_target())?,
        bind_mount(&input.bundle_root, "/.zen-bundle")?,
        bind_mount(&input.control_root.join("hosts"), "/etc/hosts")?,
        bind_mount(&input.control_root.join("hostname"), "/etc/hostname")?,
        bind_mount(&input.control_root.join("resolv.conf"), "/etc/resolv.conf")?,
        format!("--entrypoint={INIT_PATH}"),
    ];
    argv.push(format!("--name={}", input.recovery_identity()?.name()));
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
    let source = docker_bind_source(source)?;
    Ok(format!(
        "--mount=type=bind,source={source},target={target},readonly"
    ))
}

fn bind_mount_writable(source: &Path, target: &str) -> Result<String, DockerTransportError> {
    let source = docker_bind_source(source)?;
    Ok(format!("--mount=type=bind,source={source},target={target}"))
}

pub(crate) fn docker_bind_source(source: &Path) -> Result<String, DockerTransportError> {
    let source = source.to_string_lossy();
    #[cfg(windows)]
    let source = match source.strip_prefix(r"\\?\") {
        Some(path)
            if path.len() >= 3
                && path.as_bytes()[0].is_ascii_alphabetic()
                && path.as_bytes()[1] == b':'
                && matches!(path.as_bytes()[2], b'\\' | b'/') =>
        {
            path
        }
        Some(_) => return Err(DockerTransportError::InvalidInvocation),
        None => source.as_ref(),
    };
    #[cfg(not(windows))]
    let source = source.as_ref();
    if source.contains([',', '\n', '\r'])
        || !source.starts_with(|c: char| c.is_ascii_alphabetic() || c == '/' || c == '\\')
    {
        return Err(DockerTransportError::InvalidInvocation);
    }
    Ok(source.to_owned())
}

fn safe_mount_root(path: &Path) -> bool {
    path.is_absolute() && !path.to_string_lossy().contains([',', '\n', '\r'])
}

fn capability_mismatch() -> SandboxRuntimeError {
    SandboxRuntimeError::from_code(SandboxErrorCode::CapabilityMismatch)
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;

    #[test]
    fn bind_mount_removes_windows_verbatim_drive_prefix() {
        assert_eq!(
            bind_mount(Path::new(r"\\?\E:\service\snapshot"), "/workspace").unwrap(),
            r"--mount=type=bind,source=E:\service\snapshot,target=/workspace,readonly"
        );
    }
}
