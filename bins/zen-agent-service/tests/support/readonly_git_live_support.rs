//! Helpers for the explicit readonly Git development gate. All process calls
//! here belong to the test host, never to a production Git query.
use anyhow::{bail, ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};
use zen_agent_proto::control::{
    session_control_client::SessionControlClient, GetSessionReply, GetSessionRequest,
};

pub struct LiveControl {
    pub image: String,
    pub cli: PathBuf,
    pub endpoint: String,
    identity_manifest: PathBuf,
    cli_trust_root: String,
    cli_owners: Vec<String>,
    cli_writers: Vec<String>,
    cli_versions: Vec<String>,
    endpoint_owners: Vec<String>,
    pipe_server: Option<(String, String)>,
}
impl LiveControl {
    pub fn from_env() -> Result<Self> {
        let image = env("ZEN_AGENT_GIT_LIVE_IMAGE")?;
        ensure!(
            image
                .split_once("@sha256:")
                .is_some_and(|(name, hash)| !name.is_empty()
                    && hash.len() == 64
                    && hash.bytes().all(|b| b.is_ascii_hexdigit())),
            "BLOCKED:image_identity"
        );
        Ok(Self {
            image,
            cli: env("ZEN_AGENT_M2_DOCKER_CLI")?.into(),
            endpoint: env("ZEN_AGENT_M2_ENDPOINT")?,
            identity_manifest: env("ZEN_AGENT_M2_IMAGE_IDENTITY_MANIFEST")?.into(),
            cli_trust_root: env("ZEN_AGENT_M2_CLI_TRUST_ROOT")?,
            cli_owners: values("ZEN_AGENT_M2_CLI_OWNER")?,
            cli_writers: values("ZEN_AGENT_M2_CLI_WRITE_PRINCIPAL")?,
            cli_versions: values("ZEN_AGENT_GIT_LIVE_CLI_VERSIONS")?,
            endpoint_owners: values("ZEN_AGENT_M2_ENDPOINT_OWNER")?,
            pipe_server: Some((
                env("ZEN_AGENT_M2_PIPE_SERVER_PATH")?,
                env("ZEN_AGENT_M2_PIPE_SERVER_SHA256")?,
            )),
        })
    }
    pub fn command(&self, arguments: &[&str]) -> Result<String> {
        let mut command = Command::new(&self.cli);
        command
            .args(["--host", &self.endpoint])
            .args(arguments)
            .env_clear();
        if let Some(value) = std::env::var_os("SystemRoot") {
            command.env("SystemRoot", value);
        }
        let output = command.output()?;
        ensure!(
            output.stdout.len() <= 1024 * 1024 && output.stderr.len() <= 4096,
            "live.docker_control_budget"
        );
        ensure!(
            output.status.success(),
            "live.docker_control_failed:{}:{}",
            arguments.first().copied().unwrap_or("unknown"),
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(String::from_utf8(output.stdout)?)
    }
}
pub fn env(name: &str) -> Result<String> {
    let value = std::env::var(name).with_context(|| format!("BLOCKED:{name}"))?;
    ensure!(!value.trim().is_empty(), "BLOCKED:{name}");
    Ok(value)
}
fn values(name: &str) -> Result<Vec<String>> {
    Ok(env(name)?
        .split([';', ','])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect())
}
pub fn hex_file(path: &Path) -> Result<String> {
    Ok(format!("{:x}", Sha256::digest(std::fs::read(path)?)))
}
pub fn hash_bytes(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

#[cfg(unix)]
pub fn protect(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    Ok(())
}
#[cfg(windows)]
pub fn protect(path: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::{SetFileSecurityW, DACL_SECURITY_INFORMATION};
    let owner = zen_agent_adapters::inspect_docker_service_root_policy(path)?.service_identity;
    let sddl: Vec<_> = format!("D:P(A;OICI;FA;;;{owner})")
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let mut descriptor = std::ptr::null_mut();
    ensure!(
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                std::ptr::null_mut(),
            )
        } != 0,
        "live.private_acl_unavailable"
    );
    let wide: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let success = unsafe { SetFileSecurityW(wide.as_ptr(), DACL_SECURITY_INFORMATION, descriptor) };
    unsafe { LocalFree(descriptor) };
    ensure!(success != 0, "live.private_acl_unavailable");
    Ok(())
}

pub struct RunningService {
    pub endpoint: String,
    pub pool: sqlx::SqlitePool,
    pub source: PathBuf,
    pub runtime_root: PathBuf,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    handle: tokio::task::JoinHandle<Result<()>>,
}
impl RunningService {
    pub async fn start(root: &Path, control: &LiveControl, bundle: Option<&Path>) -> Result<Self> {
        std::fs::create_dir(root)?;
        protect(root)?;
        let source = root.join("sources");
        std::fs::create_dir(&source)?;
        let layout = zen_agent_core::initialize_workspace_local_profile(root)?;
        let profile_path = write_live_service_config(&layout.service_config_path, control)?;
        let mut profile: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&profile_path)?)?;
        profile["sandbox"]["docker"]["memory_mb"] = serde_json::json!(512);
        profile["sandbox"]["docker"]["max_output_bytes"] = serde_json::json!(524288);
        profile["sandbox"]["docker"]["snapshot_max_entries"] = serde_json::json!(10000);
        if let Some(bundle) = bundle {
            let manifest = zen_agent_sandbox_init_manifest(bundle)?;
            profile["sandbox"]["readonly_git"] =
                serde_json::json!({"bundle_root":bundle,"worker_sha256":manifest});
        }
        std::fs::write(&profile_path, serde_json::to_vec_pretty(&profile)?)?;
        let runtime_root = profile_path.parent().unwrap().join("sandbox-runtime");
        let docker: zen_agent_core::DockerSandboxProfileConfig =
            serde_json::from_value(profile["sandbox"]["docker"].clone())?;
        zen_agent_adapters::verify_cli_file_identity(&docker).context("live.preflight.cli")?;
        zen_agent_adapters::verify_local_endpoint_identity(&docker)
            .context("live.preflight.endpoint")?;
        let probe = zen_agent_adapters::DockerControlPlane::new(
            docker,
            zen_agent_adapters::inspect_docker_service_root_policy(&runtime_root)?,
            "git-live-preflight".into(),
            zen_agent_domain::BackendGeneration::new(1)?,
            zen_agent_domain::SecurityDigest::parse(hash_bytes(b"git-live-preflight"))?,
            std::sync::Arc::new(zen_agent_adapters::ProcessDockerCliTransport),
        );
        for (operation, stage) in [
            (zen_agent_adapters::DockerOperation::Version, "version"),
            (zen_agent_adapters::DockerOperation::Info, "info"),
            (zen_agent_adapters::DockerOperation::ImageInspect, "image"),
        ] {
            probe
                .invoke(operation)
                .await
                .with_context(|| format!("live.preflight.{stage}"))?;
        }
        probe
            .probe(&zen_agent_domain::CapabilitySet::new([]))
            .await
            .context("live.preflight.canary")?;
        let mut config = zen_agent_service::config::resolve_service_config(
            None,
            None,
            Some(layout.profile_dir),
        )?;
        config.scheduler.enabled = false;
        config.workspace_root = source.clone();
        let database_url = config.database_url.clone();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let endpoint = format!("http://{}", listener.local_addr()?);
        let (stop, stopped) = tokio::sync::oneshot::channel();
        let handle = tokio::spawn(async move {
            zen_agent_service::grpc::serve_with_listener_shutdown_and_config(
                listener,
                config,
                async move {
                    let _ = stopped.await;
                },
            )
            .await
        });
        wait_until_serving(&endpoint).await?;
        let configured = PathBuf::from(
            database_url
                .strip_prefix("sqlite://")
                .context("live.database_url")?,
        );
        let database = if configured.is_dir() {
            configured.join("runtime-v0200.sqlite3")
        } else {
            configured
        };
        let pool = sqlx::SqlitePool::connect(&format!(
            "sqlite://{}",
            database.to_string_lossy().replace('\\', "/")
        ))
        .await?;
        Ok(Self {
            endpoint,
            pool,
            source,
            runtime_root,
            stop: Some(stop),
            handle,
        })
    }
    pub async fn close(mut self) -> Result<PathBuf> {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        tokio::time::timeout(Duration::from_secs(30), &mut self.handle)
            .await
            .context("live.service_shutdown_timeout")???;
        let open: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM execution_intents_v1 WHERE lifecycle_state IN ('STARTING','RUNNING')")
            .fetch_one(&self.pool).await?;
        ensure!(open == 0, "live.nonterminal_execution_residue");
        self.pool.close().await;
        Ok(self.runtime_root.clone())
    }
}
impl Drop for RunningService {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }
}
fn zen_agent_sandbox_init_manifest(bundle: &Path) -> Result<String> {
    // Production registration and prepare perform the static ABI check. This
    // bounded test-host record pins the exact original artifact identity.
    let bytes = std::fs::read(bundle.join("manifest.json"))?;
    ensure!(bytes.len() <= 65536, "BLOCKED:manifest_size");
    let value: serde_json::Value = serde_json::from_slice(&bytes)?;
    let sha = value["entry_sha256"]
        .as_str()
        .context("BLOCKED:worker_sha256")?;
    ensure!(
        value["entry"] == "zen-agent-git-query"
            && value["interpreter"].is_null()
            && value["dependencies"] == serde_json::json!([])
            && sha == format!("sha256:{}", hex_file(&bundle.join("zen-agent-git-query"))?),
        "BLOCKED:workload_contract"
    );
    Ok(sha.into())
}
async fn wait_until_serving(endpoint: &str) -> Result<()> {
    for _ in 0..240 {
        if let Ok(mut client) =
            zen_agent_proto::control::health_control_client::HealthControlClient::connect(
                endpoint.to_owned(),
            )
            .await
        {
            if client
                .check(zen_agent_proto::control::HealthCheckRequest {})
                .await
                .is_ok()
            {
                return Ok(());
            }
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    bail!("live.service_start_timeout")
}
pub async fn session(endpoint: &str, id: &str) -> Result<GetSessionReply> {
    Ok(SessionControlClient::connect(endpoint.to_owned())
        .await?
        .get_session(GetSessionRequest {
            session_id: id.into(),
        })
        .await?
        .into_inner())
}
pub async fn terminal(endpoint: &str, id: &str, expected: &str) -> Result<GetSessionReply> {
    for _ in 0..240 {
        let reply = session(endpoint, id).await?;
        if reply.latest_task_lifecycle_state == expected {
            return Ok(reply);
        }
        ensure!(
            !matches!(
                reply.latest_task_lifecycle_state.as_str(),
                "FAILED" | "COMPLETED" | "CANCELED"
            ),
            "live.unexpected_terminal:{} expected={expected}",
            reply.latest_task_lifecycle_state
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    bail!("live.task_timeout:{expected}")
}

fn write_live_service_config(path: &Path, docker: &LiveControl) -> Result<PathBuf> {
    let identity_bytes = std::fs::read(&docker.identity_manifest)?;
    let identity: serde_json::Value = serde_json::from_slice(&identity_bytes)?;
    let service_root = path
        .parent()
        .context("product_profile_dir_missing")?
        .join("sandbox-runtime");
    if !service_root.exists() {
        std::fs::create_dir(&service_root).context("product_service_root_create")?;
    }
    protect(&service_root)?;
    let staged_identity = service_root.join("image-identity.json");
    let _ = std::fs::remove_file(&staged_identity);
    std::fs::write(&staged_identity, &identity_bytes).context("product_identity_stage")?;
    let string = |key: &str| {
        identity
            .get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| anyhow::anyhow!("product_image_identity_field_{key}"))
    };
    let pipe_servers = match &docker.pipe_server {
        Some((path, hash)) => serde_json::json!([{
            "executable_path": path,
            "sha256": hash
        }]),
        None => serde_json::json!([]),
    };
    let mut profile: serde_json::Value = serde_json::from_slice(&std::fs::read(path)?)?;
    profile["sandbox"] = serde_json::json!({
        "enabled": true,
        "security_schema_revision": "v0.20.0-m2",
        "fallback": "deny",
        "routing": {
            "local_interactive": "docker_required",
            "acp": "docker_required",
            "channel": "docker_required",
            "scheduler": "docker_required",
            "untrusted_extension": "docker_required",
            "local_executable": "docker_required",
            "mcp_stdio": "docker_required"
        },
        "docker": {
            "enabled": true,
            "image": docker.image,
            "pull_policy": "never",
            "daemon": "local_only",
            "workspace_mount": "policy",
            "read_only_rootfs": true,
            "network": "none",
            "memory_mb": 64,
            "cpu_millis": 1000,
            "pids_limit": 32,
            "tmpfs_mb": 1,
            "writable_layer_mb": 1,
            "scratch_mb": 1,
            "output_mb": 1,
            "timeout_seconds": 30,
            "max_input_bytes": 1048576,
            "max_output_bytes": 65536,
            "cap_drop_all": true,
            "no_new_privileges": true,
            "run_as_non_root": true,
            "control": {
                "cli_path": docker.cli,
                "cli_trust_root": docker.cli_trust_root,
                "allowed_cli_owners": docker.cli_owners,
                "allowed_cli_write_principals": docker.cli_writers,
                "allowed_cli_versions": docker.cli_versions,
                "cli_sha256": hex_file(&docker.cli)?,
                "endpoint": docker.endpoint,
                "allowed_endpoint_owners": docker.endpoint_owners,
                "windows_pipe_servers": pipe_servers,
                "control_timeout_seconds": 15
            },
            "image_identity": {
                "platform": string("platform")?,
                "index_digest": identity.get("index_digest"),
                "manifest_digest": string("manifest_digest")?,
                "config_digest": string("config_digest")?,
                "metadata_path": staged_identity,
                "metadata_sha256": format!("{:x}", Sha256::digest(&identity_bytes))
            },
            "container_identity": { "uid": 65532, "gid": 65532 },
            "inode_limits": { "tmpfs": 32, "scratch": 32, "output": 32 },
            "snapshot_max_entries": 64
        },
        "windows_native": null,
        "linux_native": null,
        "host_elevation": null
    });
    profile["approval"] = serde_json::json!({
        "enabled": true,
        "preset": "supervised",
        "request_ttl_seconds": 600,
        "default_decision_on_timeout": "deny",
        "allowed_scopes": ["once", "session", "exact_rule"],
        "session_grant_ttl_seconds": 28800,
        "exact_rule_grant_ttl_seconds": 86400,
        "require_execution_audit": true,
        "background_without_operator": "deny",
        "risk_rules": {
            "read": "allow",
            "workspace_write": "approve",
            "process_execute": "approve",
            "network": "approve_once",
            "install": "approve_once",
            "destructive": "approve_once",
            "credential_access": "deny",
            "host_elevation": "approve_once"
        }
    });
    std::fs::write(path, serde_json::to_vec_pretty(&profile)?)?;
    Ok(path.to_path_buf())
}
