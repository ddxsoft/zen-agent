//! Long-lived private Session containers. The existing one-shot sandbox is unchanged.
use super::docker::{
    DockerActivationEnvironmentProvider, DockerCliTransport, DockerControlPlane, DockerOperation,
    DockerSandboxRuntime, DockerServiceRootPolicy,
    EmptyProductionDockerActivationEnvironmentProvider,
};
use anyhow::{ensure, Result};
use async_trait::async_trait;
use sha2::{Digest, Sha256};
use std::{sync::Arc, time::Duration};
use zen_agent_core::DockerSandboxProfileConfig;
use zen_agent_domain::BackendGeneration;
use zen_agent_ports::{
    SessionCommand, SessionCommandOutput, SessionContainerObservation, SessionContainerPort,
    SessionContainerSpec,
};
mod stdio;

/// Effective Docker container resource limits shared by both `docker create`
/// argument construction and `docker container inspect` verification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectiveContainerLimits {
    pub cpu_millis: u32,
    pub memory_mb: u64,
    pub pids_limit: u32,
    pub tmpfs_mb: u64,
    pub uid: u32,
    pub gid: u32,
}

impl EffectiveContainerLimits {
    pub fn from_config(config: &DockerSandboxProfileConfig) -> Self {
        Self {
            cpu_millis: if config.cpu_millis == 0 {
                2000
            } else {
                config.cpu_millis
            },
            memory_mb: if config.memory_mb == 0 {
                4096
            } else {
                config.memory_mb
            },
            pids_limit: if config.pids_limit == 0 {
                256
            } else {
                config.pids_limit
            },
            tmpfs_mb: if config.tmpfs_mb == 0 {
                512
            } else {
                config.tmpfs_mb
            },
            uid: config.container_identity.uid,
            gid: config.container_identity.gid,
        }
    }

    pub fn nano_cpus(&self) -> i64 {
        i64::from(self.cpu_millis) * 1_000_000
    }

    pub fn memory_bytes(&self) -> i64 {
        i64::try_from(self.memory_mb.saturating_mul(1024 * 1024)).unwrap_or(i64::MAX)
    }

    pub fn tmpfs_mount_spec(&self) -> String {
        format!("rw,noexec,nosuid,nodev,size={}m", self.tmpfs_mb)
    }

    pub fn user_spec(&self) -> String {
        format!("{}:{}", self.uid, self.gid)
    }
}

/// Builds Docker CLI resource-limit flags from [`DockerSandboxProfileConfig`]
/// instead of hardcoded defaults.
pub fn session_container_resource_args(config: &DockerSandboxProfileConfig) -> Vec<String> {
    let limits = EffectiveContainerLimits::from_config(config);
    let cpus = if limits.cpu_millis % 1000 == 0 {
        format!("{}", limits.cpu_millis / 1000)
    } else {
        format!("{:.3}", f64::from(limits.cpu_millis) / 1000.0)
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned()
    };
    vec![
        format!("--cpus={cpus}"),
        format!("--memory={}m", limits.memory_mb),
        format!("--memory-swap={}m", limits.memory_mb),
        format!("--pids-limit={}", limits.pids_limit),
        format!("--user={}", limits.user_spec()),
        format!("--tmpfs=/tmp:{}", limits.tmpfs_mount_spec()),
    ]
}

/// Verifies that the `HostConfig` resource limits reported by `docker container inspect`
/// match the configured limits in [`DockerSandboxProfileConfig`].
pub fn verify_session_container_inspect_limits(
    config: &DockerSandboxProfileConfig,
    host: &serde_json::Value,
) -> bool {
    let limits = EffectiveContainerLimits::from_config(config);
    let expected_memory = limits.memory_bytes();
    host["PidsLimit"] == i64::from(limits.pids_limit)
        && host["Memory"] == expected_memory
        && host["MemorySwap"] == expected_memory
        && host["NanoCpus"] == limits.nano_cpus()
        && host["Tmpfs"] == serde_json::json!({ "/tmp": limits.tmpfs_mount_spec() })
}

pub struct DockerSessionContainers<T> {
    control: DockerControlPlane<T>,
    config: DockerSandboxProfileConfig,
    service: String,
}

impl<T: DockerCliTransport + 'static> DockerSessionContainers<T> {
    pub fn new(
        config: DockerSandboxProfileConfig,
        policy: DockerServiceRootPolicy,
        transport: Arc<T>,
    ) -> Result<Self> {
        ensure!(
            config.container_identity.uid == 65532 && config.container_identity.gid == 65532,
            "session.invalid_container_identity"
        );
        let environment = Arc::new(EmptyProductionDockerActivationEnvironmentProvider::new());
        // Reuse validation of pinned CLI, local endpoint policy, image manifest and private service root.
        let _ = DockerSandboxRuntime::new(
            config.clone(),
            policy.clone(),
            BackendGeneration::new(1)?,
            transport.clone(),
            environment.clone(),
        )?;
        let service = format!(
            "{:x}",
            Sha256::digest(policy.root.to_string_lossy().as_bytes())
        );
        let control = DockerControlPlane::new(
            config.clone(),
            policy,
            format!("sha256:{service}"),
            BackendGeneration::new(1)?,
            environment.identity_digest().clone(),
            transport,
        );
        Ok(Self {
            control,
            config,
            service,
        })
    }

    fn name(&self, spec: &SessionContainerSpec) -> String {
        format!(
            "zen-session-{}-{}",
            &self.service[..12],
            spec.identity.session_id.0.simple()
        )
    }

    async fn invoke(&self, args: Vec<String>) -> Result<super::docker::DockerCommandOutput> {
        Ok(self
            .control
            .invoke_session(args, Vec::new(), Duration::from_secs(30), 1024 * 1024)
            .await?)
    }

    async fn image(&self) -> Result<()> {
        let version = self.control.invoke(DockerOperation::Version).await?;
        let version = super::docker::parse_docker_version_identity(&version.stdout)?;
        self.require_platform(&version)?;
        self.check_deployment_image().await
    }

    /// Check the local engine with the production version, storage and platform policies.
    pub async fn check_deployment_engine(&self) -> Result<()> {
        self.require_platform(&self.control.inspect_engine().await?)
    }

    /// Verify the local image and its sealed metadata through the production control plane.
    pub async fn check_deployment_image(&self) -> Result<()> {
        self.control.inspect_pinned_image().await?;
        Ok(())
    }

    fn require_platform(&self, version: &super::docker::DockerVersionIdentity) -> Result<()> {
        ensure!(
            version.platform() == self.config.image_identity.platform,
            "session.container_unavailable"
        );
        Ok(())
    }

    async fn inspect(&self, spec: &SessionContainerSpec) -> Result<SessionContainerObservation> {
        let name = self.name(spec);
        let output = self
            .invoke(vec!["container".into(), "inspect".into(), name.clone()])
            .await?;
        if output.exit_code != 0 {
            let stderr = std::str::from_utf8(&output.stderr)?.trim();
            let empty = output.stdout.is_empty()
                || serde_json::from_slice::<Vec<serde_json::Value>>(&output.stdout)
                    .is_ok_and(|v| v.is_empty());
            ensure!(
                output.exit_code == 1
                    && empty
                    && (stderr == format!("Error response from daemon: No such container: {name}")
                        || stderr == format!("Error: No such container: {name}")
                        || stderr == format!("Error: No such object: {name}")),
                "session.container_identity_unknown"
            );
            return Ok(SessionContainerObservation::Absent);
        }
        let values: Vec<serde_json::Value> = serde_json::from_slice(&output.stdout)?;
        ensure!(values.len() == 1, "session.container_identity_unknown");
        self.verify_inspect(spec, &values[0])?;
        Ok(if values[0]["State"]["Running"] == true {
            SessionContainerObservation::Running
        } else {
            SessionContainerObservation::Stopped
        })
    }

    fn verify_inspect(&self, spec: &SessionContainerSpec, value: &serde_json::Value) -> Result<()> {
        let labels = &value["Config"]["Labels"];
        let host = &value["HostConfig"];
        let mounts = value["Mounts"]
            .as_array()
            .ok_or_else(|| anyhow::anyhow!("session.container_identity_unknown"))?;
        let source = spec.workspace_path.to_string_lossy();
        ensure!(
            value["Name"] == format!("/{}", self.name(spec))
                && value["Image"] == self.config.image_identity.config_digest
                && labels["zen-agent.managed"] == "session-v0.23"
                && labels["zen-agent.service"] == self.service
                && labels["zen-agent.owner_id"] == spec.identity.owner_id.0.to_string()
                && labels["zen-agent.session_id"] == spec.identity.session_id.0.to_string()
                && value["Config"]["User"]
                    == EffectiveContainerLimits::from_config(&self.config).user_spec()
                && value["Config"]["Entrypoint"] == serde_json::json!(["/usr/local/bin/python3"])
                && host["ReadonlyRootfs"] == true
                && host["NetworkMode"] == "none"
                && host["IpcMode"] == "none"
                && host["Privileged"] == false
                && host["PidMode"] == ""
                && verify_session_container_inspect_limits(&self.config, host)
                && host["CapDrop"] == serde_json::json!(["ALL"])
                && host["SecurityOpt"]
                    .as_array()
                    .is_some_and(|v| v.iter().any(|s| matches!(
                        s.as_str(),
                        Some(
                            "no-new-privileges=true"
                                | "no-new-privileges"
                                | "no-new-privileges:true"
                        )
                    )))
                && mounts.len() == 1
                && mounts[0]["Type"] == "bind"
                && mounts[0]["Destination"] == "/workspace"
                && mounts[0]["RW"] == true
                && mounts[0]["Source"] == source.as_ref(),
            "session.container_identity_unknown"
        );
        ensure!(
            host["CapAdd"].is_null()
                && host["Devices"].as_array().is_none_or(Vec::is_empty)
                && host["DeviceRequests"].is_null(),
            "session.container_identity_unknown"
        );
        Ok(())
    }
}

#[async_trait]
impl<T: DockerCliTransport + 'static> SessionContainerPort for DockerSessionContainers<T> {
    async fn check_available(&self) -> Result<()> {
        self.check_deployment_engine().await?;
        self.check_deployment_image().await
    }

    async fn open_process(
        &self,
        spec: &SessionContainerSpec,
        command: SessionCommand,
    ) -> Result<Box<dyn zen_agent_ports::SessionProcessPort>> {
        self.ensure_running(spec).await?;
        stdio::open(&self.control, &self.name(spec), command).await
    }
    fn execution_identity(&self) -> Option<String> {
        Some(format!(
            "session-v0.23:{}:{:x}",
            self.service,
            Sha256::digest(serde_json::to_vec(&self.config).ok()?)
        ))
    }
    async fn reconcile(&self, spec: &SessionContainerSpec) -> Result<SessionContainerObservation> {
        self.image().await?;
        self.inspect(spec).await
    }
    async fn measure_workspace(&self, spec: &SessionContainerSpec) -> Result<u64> {
        if self.inspect(spec).await? == SessionContainerObservation::Running {
            let output = self
                .exec(
                    spec,
                    SessionCommand {
                        argv: vec!["/opt/zen-agent/session-worker".into(), "--measure".into()],
                        cwd: "/workspace".into(),
                        stdin: vec![],
                        timeout_secs: 5,
                        max_output_bytes: 256,
                    },
                )
                .await?;
            anyhow::ensure!(output.exit_code == 0, "workspace.meter_failed");
            let measured: super::workspace_meter::WorkspaceStorageMeasurement =
                serde_json::from_slice(&output.stdout)?;
            Ok(measured.bytes)
        } else {
            let root = spec.workspace_path.clone();
            tokio::task::spawn_blocking(move || super::workspace_meter::measure_workspace(&root))
                .await?
        }
    }
    async fn ensure_running(&self, spec: &SessionContainerSpec) -> Result<()> {
        self.image().await?;
        let state = self.inspect(spec).await?;
        if state == SessionContainerObservation::Absent {
            let meta = std::fs::symlink_metadata(&spec.workspace_path)?;
            ensure!(
                meta.is_dir()
                    && !meta.file_type().is_symlink()
                    && std::fs::canonicalize(&spec.workspace_path)? == spec.workspace_path,
                "workspace.storage_link_denied"
            );
            ensure!(
                !spec
                    .workspace_path
                    .to_string_lossy()
                    .contains([',', '\n', '\r']),
                "workspace.storage_link_denied"
            );
            let mut args = vec![
                "create".into(),
                "--pull=never".into(),
                "--name".into(),
                self.name(spec),
                "--label=zen-agent.managed=session-v0.23".into(),
                format!("--label=zen-agent.service={}", self.service),
                format!("--label=zen-agent.owner_id={}", spec.identity.owner_id.0),
                format!(
                    "--label=zen-agent.session_id={}",
                    spec.identity.session_id.0
                ),
                "--network=none".into(),
                "--ipc=none".into(),
                "--read-only".into(),
                "--cap-drop=ALL".into(),
                "--security-opt=no-new-privileges=true".into(),
            ];
            args.extend(session_container_resource_args(&self.config));
            args.extend([
                format!(
                    "--mount=type=bind,src={},dst=/workspace",
                    spec.workspace_path.display()
                ),
                "--workdir=/workspace".into(),
                "--no-healthcheck".into(),
                "--entrypoint=/usr/local/bin/python3".into(),
                self.config.image_identity.config_digest.clone(),
                "-I".into(),
                "-c".into(),
                "import time; time.sleep(2147483647)".into(),
            ]);
            let output = self.invoke(args).await?;
            ensure!(output.exit_code == 0, "session.container_create_failed");
            ensure!(
                self.inspect(spec).await? == SessionContainerObservation::Stopped,
                "session.container_identity_unknown"
            );
        }
        if state != SessionContainerObservation::Running {
            let output = self.invoke(vec!["start".into(), self.name(spec)]).await?;
            ensure!(output.exit_code == 0, "session.container_unavailable");
        }
        ensure!(
            self.inspect(spec).await? == SessionContainerObservation::Running,
            "session.container_unavailable"
        );
        Ok(())
    }
    async fn exec(
        &self,
        spec: &SessionContainerSpec,
        command: SessionCommand,
    ) -> Result<SessionCommandOutput> {
        ensure!(
            command.cwd == "/workspace"
                || command
                    .cwd
                    .strip_prefix("/workspace/")
                    .is_some_and(|p| !p.is_empty()
                        && p.split('/').all(|s| !s.is_empty() && s != "." && s != "..")),
            "session.invalid_cwd"
        );
        ensure!(
            !command.argv.is_empty()
                && command.timeout_secs > 0
                && command.timeout_secs <= 60
                && command.max_output_bytes <= 100 * 1024 * 1024,
            "session.invalid_command"
        );
        self.ensure_running(spec).await?;
        let mut args = vec![
            "exec".into(),
            "--interactive".into(),
            "--user=65532:65532".into(),
            format!("--workdir={}", command.cwd),
            self.name(spec),
            "/usr/bin/env".into(),
            "-i".into(),
            "PATH=/usr/local/bin:/usr/bin:/bin".into(),
            "HOME=/tmp".into(),
            "LANG=C.UTF-8".into(),
        ];
        args.extend(command.argv);
        let output = self
            .control
            .invoke_session(
                args,
                command.stdin,
                Duration::from_secs(command.timeout_secs),
                command.max_output_bytes,
            )
            .await?;
        Ok(SessionCommandOutput {
            exit_code: output.exit_code,
            stdout: output.stdout,
            stderr: output.stderr,
        })
    }
    async fn stop(&self, spec: &SessionContainerSpec) -> Result<()> {
        let state = self.inspect(spec).await?;
        if state == SessionContainerObservation::Running {
            let output = self
                .invoke(vec!["stop".into(), "--time=5".into(), self.name(spec)])
                .await?;
            ensure!(output.exit_code == 0, "session.container_stop_failed");
        }
        if state != SessionContainerObservation::Absent {
            let output = self
                .invoke(vec!["rm".into(), "-f".into(), self.name(spec)])
                .await?;
            ensure!(output.exit_code == 0, "session.container_remove_failed");
        }
        ensure!(
            self.inspect(spec).await? == SessionContainerObservation::Absent,
            "session.container_stop_failed"
        );
        Ok(())
    }
}
