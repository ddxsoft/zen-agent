use super::RepositoryRemotePolicy;
use crate::sandbox::docker::*;
use anyhow::{ensure, Result};
use async_trait::async_trait;
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use zen_agent_core::DockerSandboxProfileConfig;
#[cfg(target_os = "linux")]
use zen_agent_domain::SessionRepositorySnapshot;
use zen_agent_domain::{BackendGeneration, RepositoryCloneOutput, RepositoryPreparation};
use zen_agent_ports::RepositoryTransferPort;

/// A fixed worker plus a byte-only CONNECT tunnel. No host Git process runs.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub struct DockerRepositoryTransfers<T> {
    control: DockerControlPlane<T>,
    config: DockerSandboxProfileConfig,
    service: String,
    policy: RepositoryRemotePolicy,
    ca_file: Option<PathBuf>,
}
impl<T: DockerCliTransport + 'static> DockerRepositoryTransfers<T> {
    pub fn new(
        config: DockerSandboxProfileConfig,
        root: DockerServiceRootPolicy,
        transport: Arc<T>,
        policy: RepositoryRemotePolicy,
        ca_file: Option<PathBuf>,
    ) -> Result<Self> {
        // Same pinned CLI/socket/image/control-directory contract as Session control.
        let _ =
            crate::DockerSessionContainers::new(config.clone(), root.clone(), transport.clone())?;
        let environment = EmptyProductionDockerActivationEnvironmentProvider::new();
        let service = format!(
            "{:x}",
            Sha256::digest(root.root.to_string_lossy().as_bytes())
        );
        let control = DockerControlPlane::new(
            config.clone(),
            root,
            format!("sha256:{service}"),
            BackendGeneration::new(1)?,
            environment.identity_digest().clone(),
            transport,
        );
        Ok(Self {
            control,
            config,
            service,
            policy,
            ca_file,
        })
    }
    fn name(&self, job: &str) -> Result<String> {
        let id = uuid::Uuid::parse_str(job)?;
        ensure!(id.to_string() == job, "repository.invalid_job");
        Ok(format!(
            "zen-repository-{}-{}",
            &self.service[..12],
            id.simple()
        ))
    }
    fn job_root(&self, staging: &Path, job: &str) -> Result<PathBuf> {
        self.name(job)?;
        let metadata = std::fs::symlink_metadata(staging)?;
        ensure!(
            metadata.is_dir()
                && !metadata.file_type().is_symlink()
                && std::fs::canonicalize(staging)? == staging,
            "repository.invalid_staging_root"
        );
        Ok(staging.join(job))
    }
    async fn invoke(
        &self,
        args: Vec<String>,
        input: Vec<u8>,
        timeout: u64,
    ) -> Result<DockerCommandOutput> {
        Ok(self
            .control
            .invoke_session(args, input, Duration::from_secs(timeout), 65536)
            .await?)
    }
    async fn inspect(&self, job: &str, path: &Path) -> Result<Option<serde_json::Value>> {
        let name = self.name(job)?;
        let output = self
            .invoke(
                vec!["container".into(), "inspect".into(), name.clone()],
                vec![],
                30,
            )
            .await?;
        if output.exit_code != 0 {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let empty = output.stdout.is_empty()
                || serde_json::from_slice::<Vec<serde_json::Value>>(&output.stdout)
                    .is_ok_and(|v| v.is_empty());
            ensure!(
                output.exit_code == 1
                    && empty
                    && [
                        format!("Error: No such object: {name}"),
                        format!("Error: No such container: {name}"),
                        format!("Error response from daemon: No such container: {name}")
                    ]
                    .iter()
                    .any(|e| stderr.trim() == e),
                "repository.worker_identity_unknown"
            );
            return Ok(None);
        }
        let values: Vec<serde_json::Value> = serde_json::from_slice(&output.stdout)?;
        ensure!(values.len() == 1, "repository.worker_identity_unknown");
        let value = &values[0];
        let host = &value["HostConfig"];
        let labels = &value["Config"]["Labels"];
        ensure!(
            value["Name"] == format!("/{name}")
                && value["Image"] == self.config.image_identity.config_digest
                && labels["zen-agent.managed"] == "repository-v0.23"
                && labels["zen-agent.service"] == self.service
                && labels["zen-agent.job_id"] == job
                && value["Config"]["User"] == "65532:65532"
                && value["Config"]["Entrypoint"] == serde_json::json!(["/usr/local/bin/python3"])
                && ["--clone", "--verify", "--publish", "--probe"]
                    .iter()
                    .any(|mode| value["Config"]["Cmd"]
                        == serde_json::json!([
                            "-I",
                            "/opt/zen-agent/git-transfer-worker.py",
                            mode
                        ]))
                && host["NetworkMode"] == "none"
                && host["ReadonlyRootfs"] == true
                && host["Privileged"] == false
                && host["PidMode"] == ""
                && host["IpcMode"] == "none"
                && host["PidsLimit"] == 256
                && host["Memory"] == 4_i64 * 1024 * 1024 * 1024
                && host["MemorySwap"] == 4_i64 * 1024 * 1024 * 1024
                && host["NanoCpus"] == 2_000_000_000_i64
                && host["CapDrop"] == serde_json::json!(["ALL"])
                && host["CapAdd"].is_null()
                && host["Devices"].as_array().is_none_or(Vec::is_empty)
                && host["DeviceRequests"].is_null()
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
                && host["Tmpfs"] == serde_json::json!({"/tmp":"rw,noexec,nosuid,nodev,size=512m"})
                && value["Mounts"].as_array().is_some_and(|v| v.len() == 1
                    && v[0]["Type"] == "bind"
                    && v[0]["Source"] == path.to_string_lossy().as_ref()
                    && v[0]["Destination"] == "/job"
                    && v[0]["RW"] == true),
            "repository.worker_identity_unknown"
        );
        Ok(Some(values.into_iter().next().unwrap()))
    }
    async fn run_job(
        &self,
        job_id: &str,
        remote_url: &str,
        mode: &str,
        payload: serde_json::Value,
        bundle: Option<&[u8]>,
        staging: &Path,
    ) -> Result<serde_json::Value> {
        ensure!(
            matches!(mode, "--clone" | "--verify" | "--publish" | "--probe"),
            "repository.invalid_operation"
        );
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (job_id, remote_url, payload, bundle, staging);
            anyhow::bail!("repository.linux_worker_required");
        }
        #[cfg(target_os = "linux")]
        {
            let (remote, address) = self.policy.resolve(remote_url).await?;
            let version = self.control.invoke(DockerOperation::Version).await?;
            ensure!(
                parse_docker_version_identity(&version.stdout)?.platform()
                    == self.config.image_identity.platform,
                "repository.worker_unavailable"
            );
            let image = self.control.invoke(DockerOperation::ImageInspect).await?;
            parse_docker_image_identity(
                &image.stdout,
                &std::fs::read(&self.config.image_identity.metadata_path)?,
                &self.config,
            )?;
            std::fs::create_dir_all(staging)?;
            private_directory(staging)?;
            let path = self.job_root(staging, &job_id)?;
            std::fs::create_dir(&path)?;
            private_directory(&path)?;
            if let Some(ca) = &self.ca_file {
                let mut options = std::fs::OpenOptions::new();
                use std::os::unix::fs::OpenOptionsExt;
                options
                    .read(true)
                    .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
                use std::io::Read;
                let file = options.open(ca)?;
                let metadata = file.metadata()?;
                ensure!(
                    metadata.is_file() && metadata.len() <= 1024 * 1024,
                    "repository.invalid_ca"
                );
                let mut bytes = Vec::new();
                file.take(1024 * 1024 + 1).read_to_end(&mut bytes)?;
                ensure!(
                    bytes.len() as u64 == metadata.len(),
                    "repository.invalid_ca"
                );
                std::fs::write(path.join("ca.pem"), bytes)?;
            }
            if let Some(bundle) = bundle {
                ensure!(bundle.len() <= 16 * 1024 * 1024, "repository.bundle_limit");
                use std::io::Write;
                use std::os::unix::fs::OpenOptionsExt;
                let mut file = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o440)
                    .open(path.join("candidate.bundle"))?;
                file.write_all(bundle)?;
                file.sync_all()?;
            }
            let authority = format!(
                "{}:{}",
                remote.host().unwrap(),
                remote.port_or_known_default().unwrap()
            );
            let _tunnel = tunnel(&path.join(".transport.sock"), authority, address)?;
            let name = self.name(&job_id)?;
            let args = vec![
                "container".into(),
                "create".into(),
                "--interactive".into(),
                "--name".into(),
                name.clone(),
                "--label".into(),
                "zen-agent.managed=repository-v0.23".into(),
                "--label".into(),
                format!("zen-agent.service={}", self.service),
                "--label".into(),
                format!("zen-agent.job_id={}", job_id),
                "--network".into(),
                "none".into(),
                "--read-only".into(),
                "--ipc".into(),
                "none".into(),
                "--cap-drop".into(),
                "ALL".into(),
                "--security-opt".into(),
                "no-new-privileges=true".into(),
                "--cpus".into(),
                "2".into(),
                "--memory".into(),
                "4g".into(),
                "--memory-swap".into(),
                "4g".into(),
                "--pids-limit".into(),
                "256".into(),
                "--user".into(),
                "65532:65532".into(),
                "--tmpfs".into(),
                "/tmp:rw,noexec,nosuid,nodev,size=512m".into(),
                "--mount".into(),
                format!("type=bind,src={},dst=/job", path.display()),
                "--workdir".into(),
                "/job".into(),
                "--entrypoint".into(),
                "/usr/local/bin/python3".into(),
                self.config.image_identity.config_digest.clone(),
                "-I".into(),
                "/opt/zen-agent/git-transfer-worker.py".into(),
                mode.into(),
            ];
            ensure!(
                self.invoke(args, vec![], 30).await?.exit_code == 0,
                "repository.worker_unavailable"
            );
            let created = self
                .inspect(&job_id, &path)
                .await?
                .ok_or_else(|| anyhow::anyhow!("repository.worker_unavailable"))?;
            ensure!(
                created["State"]["Running"] == false,
                "repository.worker_identity_unknown"
            );
            let output = self
                .invoke(
                    vec![
                        "container".into(),
                        "start".into(),
                        "--attach".into(),
                        "--interactive".into(),
                        name,
                    ],
                    serde_json::to_vec(&payload)?,
                    55,
                )
                .await?;
            let finished = self
                .inspect(&job_id, &path)
                .await?
                .ok_or_else(|| anyhow::anyhow!("repository.worker_unavailable"))?;
            ensure!(
                output.exit_code == 0
                    && finished["State"]["Running"] == false
                    && finished["State"]["ExitCode"] == 0,
                "repository.transfer_failed"
            );
            let image = self.control.invoke(DockerOperation::ImageInspect).await?;
            parse_docker_image_identity(
                &image.stdout,
                &std::fs::read(&self.config.image_identity.metadata_path)?,
                &self.config,
            )?;
            Ok(serde_json::from_slice(&output.stdout)
                .map_err(|_| anyhow::anyhow!("repository.invalid_worker_result"))?)
        }
    }
}

#[async_trait]
impl<T: DockerCliTransport + 'static> RepositoryTransferPort for DockerRepositoryTransfers<T> {
    async fn verify_candidate(
        &self,
        c: &zen_agent_domain::RepositoryPublishCandidate,
        token: &str,
        bundle: &[u8],
        staging: &Path,
    ) -> Result<zen_agent_domain::RepositoryCandidateVerification> {
        check_candidate(c, Some(bundle))?;
        let value = self
            .run_job(
                &c.candidate_id,
                &c.binding.remote_url,
                "--verify",
                candidate_payload(c, token),
                Some(bundle),
                staging,
            )
            .await?;
        let verified: zen_agent_domain::RepositoryCandidateVerification =
            serde_json::from_value(value)?;
        ensure!(
            verified.summary.len() <= 1024
                && verified
                    .expected_remote_sha
                    .as_deref()
                    .is_none_or(zen_agent_domain::valid_repository_sha),
            "repository.invalid_worker_result"
        );
        Ok(verified)
    }
    async fn publish_candidate(
        &self,
        c: &zen_agent_domain::RepositoryPublishCandidate,
        token: &str,
        bundle: &[u8],
        staging: &Path,
    ) -> Result<zen_agent_domain::RepositoryPublishOutcome> {
        check_candidate(c, Some(bundle))?;
        let value = self
            .run_job(
                &c.candidate_id,
                &c.binding.remote_url,
                "--publish",
                candidate_payload(c, token),
                Some(bundle),
                staging,
            )
            .await?;
        let status = value["publish_status"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("repository.invalid_worker_result"))?;
        ensure!(
            matches!(status, "Published" | "RemoteConflict" | "NeedsAttention"),
            "repository.invalid_worker_result"
        );
        Ok(zen_agent_domain::RepositoryPublishOutcome {
            remote_url: c.binding.remote_url.clone(),
            branch: c.branch.clone(),
            head_sha: c.head_sha.clone(),
            publish_status: status.into(),
        })
    }
    async fn probe_candidate(
        &self,
        c: &zen_agent_domain::RepositoryPublishCandidate,
        token: &str,
        staging: &Path,
    ) -> Result<Option<String>> {
        check_candidate(c, None)?;
        let value = self
            .run_job(
                &c.candidate_id,
                &c.binding.remote_url,
                "--probe",
                candidate_payload(c, token),
                None,
                staging,
            )
            .await?;
        let observed: Option<String> = serde_json::from_value(value["remote_sha"].clone())?;
        ensure!(
            observed
                .as_deref()
                .is_none_or(zen_agent_domain::valid_repository_sha),
            "repository.invalid_worker_result"
        );
        Ok(observed)
    }
    async fn clone_repository(
        &self,
        preparation: &RepositoryPreparation,
        token: &str,
        staging: &Path,
    ) -> Result<RepositoryCloneOutput> {
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (preparation, token, staging);
            anyhow::bail!("repository.linux_worker_required");
        }
        #[cfg(target_os = "linux")]
        {
            ensure!(
                preparation.state == "Fetching" && preparation.size > 0,
                "repository.invalid_job"
            );
            let binding = preparation
                .binding
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("repository.invalid_job"))?;
            let branch = format!(
                "zen/{}/{}",
                preparation.owner_id.0, preparation.session_id.0
            );
            let payload = serde_json::json!({"remote_url":binding.remote_url,"default_ref":binding.default_ref,"branch":branch,"token":token,"max_bytes":preparation.size});
            let value = self
                .run_job(
                    &preparation.job_id,
                    &binding.remote_url,
                    "--clone",
                    payload,
                    None,
                    staging,
                )
                .await?;
            #[derive(serde::Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Cloned {
                base_sha: String,
                size: u64,
            }
            let cloned: Cloned = serde_json::from_value(value)
                .map_err(|_| anyhow::anyhow!("repository.invalid_clone_result"))?;
            ensure!(
                cloned.size <= preparation.size
                    && zen_agent_domain::valid_repository_sha(&cloned.base_sha),
                "repository.invalid_clone_result"
            );
            Ok(RepositoryCloneOutput {
                snapshot: SessionRepositorySnapshot {
                    binding_id: binding.binding_id,
                    binding_version: binding.binding_version,
                    credential_version: preparation.credential_version.unwrap(),
                    base_sha: cloned.base_sha,
                    head_branch: branch,
                },
                size: cloned.size,
            })
        }
    }
    async fn cleanup_job(&self, job: &str, staging: &Path) -> Result<()> {
        self.name(job)?;
        // A removed host directory does not prove that Docker stopped its mount.
        std::fs::create_dir_all(staging)?;
        let path = self.job_root(staging, job)?;
        if let Some(value) = self.inspect(job, &path).await? {
            let name = self.name(job)?;
            if value["State"]["Running"] == true {
                ensure!(
                    self.invoke(
                        vec![
                            "container".into(),
                            "stop".into(),
                            "--time".into(),
                            "1".into(),
                            name.clone()
                        ],
                        vec![],
                        30
                    )
                    .await?
                    .exit_code
                        == 0,
                    "repository.cleanup_unproven"
                );
                let stopped = self
                    .inspect(job, &path)
                    .await?
                    .ok_or_else(|| anyhow::anyhow!("repository.cleanup_unproven"))?;
                ensure!(
                    stopped["State"]["Running"] == false,
                    "repository.cleanup_unproven"
                );
            }
            ensure!(
                self.invoke(vec!["container".into(), "rm".into(), name], vec![], 30)
                    .await?
                    .exit_code
                    == 0,
                "repository.cleanup_unproven"
            );
            ensure!(
                self.inspect(job, &path).await?.is_none(),
                "repository.cleanup_unproven"
            );
        }
        if let Ok(meta) = std::fs::symlink_metadata(&path) {
            ensure!(
                meta.is_dir()
                    && !meta.file_type().is_symlink()
                    && std::fs::canonicalize(&path)? == path,
                "repository.invalid_staging_root"
            );
            std::fs::remove_dir_all(path)?;
        }
        Ok(())
    }
}

fn check_candidate(
    c: &zen_agent_domain::RepositoryPublishCandidate,
    bundle: Option<&[u8]>,
) -> Result<()> {
    ensure!(
        c.binding.publish_enabled
            && c.owner_id == c.binding.owner_id
            && c.workspace_id == c.binding.workspace_id
            && c.branch == format!("refs/heads/zen/{}/{}", c.owner_id.0, c.session_id.0)
            && c.branch != c.binding.default_ref
            && zen_agent_domain::valid_repository_sha(&c.base_sha)
            && zen_agent_domain::valid_repository_sha(&c.head_sha)
            && c.expected_remote_sha
                .as_deref()
                .is_none_or(zen_agent_domain::valid_repository_sha),
        "repository.invalid_candidate"
    );
    if let Some(bytes) = bundle {
        ensure!(
            bytes.len() as u64 == c.size
                && bytes.len() <= 16 * 1024 * 1024
                && format!("{:x}", Sha256::digest(bytes)) == c.bundle_hash,
            "repository.bundle_changed"
        );
    }
    Ok(())
}
fn candidate_payload(
    c: &zen_agent_domain::RepositoryPublishCandidate,
    token: &str,
) -> serde_json::Value {
    serde_json::json!({"remote_url":c.binding.remote_url,"default_ref":c.binding.default_ref,"branch":c.branch.strip_prefix("refs/heads/").unwrap_or(""),"token":token,"max_bytes":100*1024*1024,"candidate":c})
}

#[cfg(target_os = "linux")]
fn private_directory(path: &Path) -> Result<()> {
    use std::os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, PermissionsExt},
    };
    let metadata = std::fs::symlink_metadata(path)?;
    ensure!(
        metadata.is_dir()
            && !metadata.file_type().is_symlink()
            && metadata.uid() == unsafe { libc::geteuid() },
        "repository.invalid_staging_root"
    );
    let name = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    ensure!(
        unsafe { libc::chown(name.as_ptr(), u32::MAX, 65532) } == 0,
        "repository.staging_group_required"
    );
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o2770))?;
    Ok(())
}

#[cfg(target_os = "linux")]
struct Tunnel(tokio::task::JoinHandle<()>);
#[cfg(target_os = "linux")]
impl Drop for Tunnel {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[cfg(target_os = "linux")]
fn tunnel(path: &Path, authority: String, address: std::net::SocketAddr) -> Result<Tunnel> {
    use std::os::{
        fd::AsRawFd,
        unix::fs::{OpenOptionsExt, PermissionsExt},
    };
    // sockaddr_un is limited to 108 bytes. Bind through a directory descriptor;
    // the socket still lives in the exact private job mount at /job/.transport.sock.
    let directory = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(
            path.parent()
                .ok_or_else(|| anyhow::anyhow!("repository.invalid_staging_root"))?,
        )?;
    let socket = PathBuf::from(format!("/proc/self/fd/{}", directory.as_raw_fd())).join(
        path.file_name()
            .ok_or_else(|| anyhow::anyhow!("repository.invalid_staging_root"))?,
    );
    let listener = tokio::net::UnixListener::bind(socket)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o660))?;
    Ok(Tunnel(tokio::spawn(async move {
        let mut jobs = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                incoming=listener.accept(), if jobs.len()<8 => {
                    let Ok((stream,_))=incoming else {break}; let authority=authority.clone();
                    jobs.spawn(async move {let _=tokio::time::timeout(Duration::from_secs(55),connect(stream,&authority,address)).await;});
                },
                _=jobs.join_next(), if !jobs.is_empty()=>{},
            }
        }
    })))
}

#[cfg(target_os = "linux")]
async fn connect(
    mut stream: tokio::net::UnixStream,
    authority: &str,
    address: std::net::SocketAddr,
) -> Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut header = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), async {
        while !header.ends_with(b"\r\n\r\n") {
            ensure!(header.len() < 8192, "repository.invalid_tunnel");
            header.push(stream.read_u8().await?);
        }
        Ok::<_, anyhow::Error>(())
    })
    .await??;
    let text = std::str::from_utf8(&header)?;
    let first = text.split("\r\n").next().unwrap_or("");
    ensure!(
        first == format!("CONNECT {authority} HTTP/1.1")
            || first == format!("CONNECT {authority} HTTP/1.0"),
        "repository.tunnel_target_denied"
    );
    // The validated DNS result is pinned here; the worker cannot choose/rebind it.
    let mut upstream = tokio::time::timeout(
        Duration::from_secs(10),
        tokio::net::TcpStream::connect(address),
    )
    .await??;
    stream
        .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
        .await?;
    tokio::io::copy_bidirectional(&mut stream, &mut upstream).await?;
    Ok(())
}
