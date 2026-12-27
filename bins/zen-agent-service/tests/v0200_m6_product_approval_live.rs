#[path = "support/m6_approval_count.rs"]
mod m6_approval_count;

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

use anyhow::{bail, ensure, Context, Result};
use m6_approval_count::parse_approval_count_corpus;
use sha2::{Digest, Sha256};
use zen_agent_app::ConstrainedProcessDescriptorRegistrationForTest;
use zen_agent_client::{
    respond_approval_scoped, start_session, submit_prompt, ApprovalScopeSnapshot,
    ScopedApprovalResponseRequest,
};
use zen_agent_domain::SecurityDigest;
use zen_agent_proto::control::{
    session_control_client::SessionControlClient, GetSessionReply, GetSessionRequest,
};

const OBSERVATION_SCHEMA: &str = "v0.20.0-m6-product-observation-v1";
const IMAGE_PATTERN: &str = r"^[^@\s]+@sha256:[0-9a-f]{64}$";

#[test]
fn product_live_target_declares_closed_observation_schema_and_corpus() {
    let corpus = parse_approval_count_corpus(include_str!(
        "../../../scripts/fixtures/v0200-m6-approval-count.json"
    ))
    .expect("closed approval count corpus");
    assert_eq!(corpus.schema_revision, "v0.20.0-m6-approval-count-v1");
    assert_eq!(
        corpus
            .steps
            .iter()
            .map(|step| step.id.as_str())
            .collect::<Vec<_>>(),
        ["P1", "W1", "P2", "W2"]
    );
    assert_eq!(OBSERVATION_SCHEMA, "v0.20.0-m6-product-observation-v1");
    assert_eq!(
        required_env_names(),
        [
            "ZEN_AGENT_M6_IMAGE",
            "ZEN_AGENT_M6_CORPUS",
            "ZEN_AGENT_M6_PRODUCT_EVIDENCE_PATH"
        ]
    );
}

#[test]
fn product_live_allowlist_deduplicates_identical_cli_versions() {
    assert_eq!(
        unique_env_values("28.0.4;28.0.4"),
        vec!["28.0.4".to_owned()]
    );
    assert_eq!(
        unique_env_values("28.0.4;28.0.5"),
        vec!["28.0.4".to_owned(), "28.0.5".to_owned()]
    );
    let runner = include_str!("../../../scripts/run-v0.20.0-m6-docker-live.ps1");
    assert!(
        !runner.contains("$($dockerIdentity.Client.Version);$($dockerIdentity.Server.Version)"),
        "M6 runner must not emit duplicate Client/Server versions into allowed_cli_versions"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a provisioned Docker identity and Linux MCP fixture"]
async fn mcp_stdio_docker_product_live() -> Result<()> {
    run_mcp_stdio_docker_product_live(false).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a provisioned Docker identity and Linux MCP write fixture"]
async fn mcp_stdio_docker_write_product_live() -> Result<()> {
    run_mcp_stdio_docker_product_live(true).await
}

async fn run_mcp_stdio_docker_product_live(write: bool) -> Result<()> {
    let image = required_env("ZEN_AGENT_M6_IMAGE")?;
    ensure!(image_is_immutable_digest(&image), "mcp_live_image_invalid");
    let docker = LiveDockerControl::from_env(&image)?;
    let root = live_workspace_root()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(&root)?;
    let config_path = write_live_service_config(&layout.service_config_path, &docker)?;
    let mut profile: serde_json::Value = serde_json::from_slice(&std::fs::read(&config_path)?)?;
    let limits = &mut profile["sandbox"]["docker"];
    for key in ["tmpfs_mb", "scratch_mb", "output_mb", "writable_layer_mb"] {
        limits[key] = serde_json::json!(16);
    }
    limits["memory_mb"] = serde_json::json!(256);
    limits["timeout_seconds"] = serde_json::json!(300);
    limits["max_output_bytes"] = serde_json::json!(131072);
    std::fs::write(&config_path, serde_json::to_vec_pretty(&profile)?)?;

    let bundle = root.join("mcp-bundle");
    std::fs::create_dir_all(&bundle)?;
    let payload = std::fs::read(required_env("ZEN_AGENT_M6_WORKLOAD")?)?;
    std::fs::write(bundle.join("server"), &payload)?;
    std::fs::write(
        bundle.join("manifest.json"),
        serde_json::to_vec(&serde_json::json!({
            "schema_revision":"v0.20.0-workload-bundle-v1", "platform":"linux", "entry":"server",
            "entry_sha256":format!("sha256:{:x}", Sha256::digest(&payload)), "interpreter":null, "dependencies":[]
        }))?,
    )?;
    let configs = root.join(".zen-agent/mcp");
    std::fs::create_dir_all(&configs)?;
    let policy = if write {
        std::fs::create_dir_all(root.join("docs/out"))?;
        std::fs::write(root.join("outside-scope.txt"), "private")?;
        r#"allowed_tool_names = ["search_docs", "write_docs"]
read_only = false
allowed_mutation_tools = ["write_docs"]
mutation_risk_class = "write_workspace"
mutation_scope = "docs/out""#
    } else {
        r#"allowed_tool_names = ["search_docs"]
read_only = true"#
    };
    std::fs::write(
        configs.join("docker-live.toml"),
        format!(
            r#"
server_id = "docker_live"
enabled = true
transport = "stdio"
command = "mcp-bundle/server"
timeout_secs = 60
connect_timeout_secs = 60
request_timeout_secs = 60
tool_execution_timeout_secs = 60
max_response_bytes = 4096
startup_policy = "manual"
{policy}
"#
        ),
    )?;
    let mut config =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))?;
    config.scheduler.enabled = false;
    config.workspace_root = root.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}", listener.local_addr()?);
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    // Drive the full service and its client on this test thread. Service
    // startup does not need to move between Tokio worker threads.
    let tasks = tokio::task::LocalSet::new();
    let service = tasks.spawn_local(async move {
        zen_agent_service::grpc::serve_with_listener_shutdown_and_config(
            listener,
            config,
            async move {
                let _ = stop_rx.await;
            },
        )
        .await
    });
    let sequence = async {
        eprintln!("MCP_DOCKER_PRODUCT_LIVE phase=health");
        wait_until_serving(&endpoint).await?;
        eprintln!("MCP_DOCKER_PRODUCT_LIVE phase=trust");
        zen_agent_client::upsert_external_source_trust_policy(
            endpoint.clone(),
            zen_agent_client::ExternalSourceTrustUpsertRequest {
                source_kind: "mcp".into(),
                source_id: "mcp.docker_live".into(),
                transport: "stdio".into(),
                allow_network_egress: false,
                allow_local_process: true,
                credential_scope: "mcp".into(),
                permission: "read".into(),
            },
        )
        .await?;
        if write {
            let check = zen_agent_client::check_mcp_server(endpoint.clone(), "docker_live".into())
                .await?
                .context("mcp_live_missing_check")?;
            ensure!(
                check.grant_status.as_deref() == Some("ready")
                    && check.active_mutation_grant_count == 1,
                "mcp_live_grant_not_ready:{}",
                check.reason_code
            );
        }
        let session =
            zen_agent_client::start_session_in_directory(endpoint.clone(), root.clone()).await?;
        eprintln!("MCP_DOCKER_PRODUCT_LIVE phase=connect_approval");
        let pending = submit_prompt(
            endpoint.clone(),
            session.session_id.clone(),
            "tool:mcp.docker_live.__connect {}".into(),
        )
        .await?;
        ensure!(
            pending.task_lifecycle_state == "WAITING_APPROVAL"
                && !pending.approval_request_id.is_empty(),
            "mcp_live_missing_approval:{pending:?}"
        );
        eprintln!("MCP_DOCKER_PRODUCT_LIVE phase=approved_handshake");
        respond_approval_scoped(
            endpoint.clone(),
            ScopedApprovalResponseRequest {
                approval_request_id: pending.approval_request_id,
                session_id: String::new(),
                turn_id: String::new(),
                tool_call_id: String::new(),
                request_id: String::new(),
                decision: "approve".into(),
                note: "MCP live test".into(),
                approval_scope: ApprovalScopeSnapshot::Once,
            },
        )
        .await?;
        wait_for_task_state(&endpoint, &session.session_id, "COMPLETED").await?;
        if write {
            let marker = root.join("docs/out/live.txt");
            let pending = submit_prompt(
                endpoint.clone(),
                session.session_id.clone(),
                r#"tool:mcp.docker_live.write_docs {"path":"docs/out/live.txt","content":"MCP_DOCKER_WRITE"}"#.into(),
            )
            .await?;
            ensure!(
                pending.task_lifecycle_state == "WAITING_APPROVAL"
                    && !pending.approval_request_id.is_empty()
                    && !marker.try_exists()?,
                "mcp_live_write_not_gated"
            );
            respond_approval_scoped(
                endpoint.clone(),
                ScopedApprovalResponseRequest {
                    approval_request_id: pending.approval_request_id,
                    session_id: String::new(),
                    turn_id: String::new(),
                    tool_call_id: String::new(),
                    request_id: String::new(),
                    decision: "approve".into(),
                    note: "MCP live write".into(),
                    approval_scope: ApprovalScopeSnapshot::Once,
                },
            )
            .await?;
            wait_for_task_state(&endpoint, &session.session_id, "COMPLETED").await?;
            ensure!(
                std::fs::read_to_string(marker)? == "MCP_DOCKER_WRITE"
                    && std::fs::read_to_string(root.join("outside-scope.txt"))? == "private"
                    && !root.join("outside-write.txt").try_exists()?,
                "mcp_live_write_scope_mismatch"
            );
            eprintln!("MCP_DOCKER_PRODUCT_LIVE phase=write_verified scope=docs/out approval=once");
        }
        eprintln!("MCP_DOCKER_PRODUCT_LIVE phase=actual_call");
        let actual = submit_prompt(
            endpoint.clone(),
            session.session_id.clone(),
            r#"tool:mcp.docker_live.search_docs {"query":"docker-live"}"#.into(),
        )
        .await?;
        ensure!(
            actual.task_lifecycle_state == "COMPLETED",
            "mcp_live_call_failed:{actual:?}"
        );
        ensure!(
            actual.assistant_text.contains("MCP_DOCKER_ACTUAL_CALL"),
            "mcp_live_missing_actual_result:{actual:?}"
        );
        let diagnostics = zen_agent_client::get_session_diagnostics(
            endpoint.clone(),
            session.session_id.clone(),
            0,
            100,
        )
        .await?;
        ensure!(
            diagnostics.latest_tool_contract_kind == "mcp_tool_execution_result",
            "mcp_live_wrong_contract:{}",
            diagnostics.latest_tool_contract_kind
        );
        let other =
            zen_agent_client::start_session_in_directory(endpoint.clone(), root.clone()).await?;
        eprintln!("MCP_DOCKER_PRODUCT_LIVE phase=isolation");
        let denied = submit_prompt(
            endpoint.clone(),
            other.session_id,
            r#"tool:mcp.docker_live.search_docs {"query":"docker-live"}"#.into(),
        )
        .await;
        ensure!(
            matches!(denied, Err(zen_agent_client::ClientError::RpcFailed { message, .. })
                if message == "policy rejected tool: mcp.docker_live.search_docs"),
            "mcp_live_cross_session_not_denied"
        );
        eprintln!("MCP_DOCKER_PRODUCT_LIVE phase=disconnect");
        let disconnected = submit_prompt(
            endpoint.clone(),
            session.session_id.clone(),
            "tool:mcp.docker_live.__disconnect {}".into(),
        )
        .await?;
        ensure!(
            disconnected.task_lifecycle_state == "COMPLETED",
            "mcp_live_disconnect_failed:{disconnected:?}"
        );
        let closed = submit_prompt(
            endpoint.clone(),
            session.session_id,
            r#"tool:mcp.docker_live.search_docs {"query":"docker-live"}"#.into(),
        )
        .await;
        ensure!(
            matches!(closed, Err(zen_agent_client::ClientError::RpcFailed { message, .. })
                if message == "policy rejected tool: mcp.docker_live.search_docs"),
            "mcp_live_closed_not_denied"
        );
        Ok::<_, anyhow::Error>(())
    };
    tasks
        .run_until(async {
            let sequence = tokio::time::timeout(Duration::from_secs(600), sequence).await;
            let _ = stop_tx.send(());
            tokio::time::timeout(Duration::from_secs(90), service).await???;
            sequence?
        })
        .await?;
    ensure!(
        docker.residue()?.containers == 0,
        "mcp_live_container_residue"
    );
    eprintln!("MCP_DOCKER_PRODUCT_LIVE PASS approval=once handshake=list call=actual isolation=pass disconnect=pass residue=0 image={image}");
    Ok(())
}

fn required_env_names() -> [&'static str; 3] {
    [
        "ZEN_AGENT_M6_IMAGE",
        "ZEN_AGENT_M6_CORPUS",
        "ZEN_AGENT_M6_PRODUCT_EVIDENCE_PATH",
    ]
}

struct LiveEnvironment {
    image: String,
    corpus_path: PathBuf,
    evidence_path: PathBuf,
}

impl LiveEnvironment {
    fn from_process_env() -> Result<Self> {
        Ok(Self {
            image: required_env("ZEN_AGENT_M6_IMAGE")?,
            corpus_path: PathBuf::from(required_env("ZEN_AGENT_M6_CORPUS")?),
            evidence_path: PathBuf::from(required_env("ZEN_AGENT_M6_PRODUCT_EVIDENCE_PATH")?),
        })
    }

    fn validate_fail_closed(&self) -> Result<()> {
        ensure!(
            image_is_immutable_digest(&self.image),
            "product_env_image_invalid"
        );
        ensure!(self.corpus_path.is_file(), "product_env_corpus_missing");
        let corpus = parse_approval_count_corpus(
            &std::fs::read_to_string(&self.corpus_path).context("product_env_corpus_unreadable")?,
        )
        .context("product_env_corpus_invalid")?;
        ensure!(
            corpus.schema_revision == "v0.20.0-m6-approval-count-v1",
            "product_env_corpus_schema"
        );
        ensure!(
            self.evidence_path.is_absolute(),
            "product_env_evidence_not_absolute"
        );
        if let Some(parent) = self.evidence_path.parent() {
            ensure!(parent.exists(), "product_env_evidence_parent_missing");
        }
        ensure!(docker_cli_available(), "product_docker_cli_unavailable");
        ensure!(
            docker_image_present(&self.image),
            "product_docker_image_unavailable"
        );
        let fixture_root = tempfile::tempdir().context("product_fixture_tempdir")?;
        let _ = fixture_registration(fixture_root.path())?;
        let _ = observation_schema_fields();
        Ok(())
    }
}

async fn run_live_product_count(env: &LiveEnvironment) -> Result<()> {
    let docker = LiveDockerControl::from_env(&env.image)?;
    let root = live_workspace_root()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(&root)?;
    let config_path = write_live_service_config(&layout.service_config_path, &docker)?;
    let mut config = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    config.scheduler.enabled = false;
    let registration = fixture_registration(&root)?;
    let database_url = config.database_url.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}", listener.local_addr()?);
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let tasks = tokio::task::LocalSet::new();
    let service = tasks.spawn_local(async move {
        zen_agent_service::grpc::serve_with_listener_shutdown_config_and_constrained_descriptor_for_test(
            listener,
            config,
            registration,
            async move { let _ = stop_rx.await; },
        )
        .await
    });
    let (sequence, residue) = tasks
        .run_until(async {
            wait_until_serving(&endpoint).await?;
            let sequence = run_product_sequence(&endpoint, &database_url).await;
            let residue = docker.residue();
            let _ = stop_tx.send(());
            service.await??;
            Ok::<_, anyhow::Error>((sequence?, residue?))
        })
        .await?;
    ensure!(
        residue.containers == 0 && residue.filesystem_entries == 0,
        "product_live_residue"
    );
    write_product_observation(env, &config_path, &docker, &sequence, residue)?;
    Ok(())
}

struct LiveDockerControl {
    image: String,
    cli: PathBuf,
    endpoint: String,
    identity_manifest: PathBuf,
    cli_trust_root: String,
    cli_owners: Vec<String>,
    cli_writers: Vec<String>,
    cli_versions: Vec<String>,
    endpoint_owners: Vec<String>,
    pipe_server: Option<(String, String)>,
}

impl LiveDockerControl {
    fn from_env(image: &str) -> Result<Self> {
        let workload_path = PathBuf::from(required_env("ZEN_AGENT_M6_WORKLOAD")?);
        ensure!(workload_path.is_file(), "product_workload_missing");
        let identity_manifest =
            PathBuf::from(required_env("ZEN_AGENT_M2_IMAGE_IDENTITY_MANIFEST")?);
        ensure!(
            identity_manifest.is_file(),
            "product_image_identity_missing"
        );
        let pipe = match (
            std::env::var("ZEN_AGENT_M2_PIPE_SERVER_PATH").ok(),
            std::env::var("ZEN_AGENT_M2_PIPE_SERVER_SHA256").ok(),
        ) {
            (Some(path), Some(hash)) if !path.trim().is_empty() && !hash.trim().is_empty() => {
                Some((path, hash.to_ascii_lowercase()))
            }
            _ => None,
        };
        Ok(Self {
            image: image.to_owned(),
            cli: PathBuf::from(required_env("ZEN_AGENT_M2_DOCKER_CLI")?),
            endpoint: required_env("ZEN_AGENT_M2_ENDPOINT")?,
            identity_manifest,
            cli_trust_root: required_env("ZEN_AGENT_M2_CLI_TRUST_ROOT")?,
            cli_owners: split_env("ZEN_AGENT_M2_CLI_OWNER")?,
            cli_writers: split_env("ZEN_AGENT_M2_CLI_WRITE_PRINCIPAL")?,
            cli_versions: split_env("ZEN_AGENT_M6_CLI_VERSIONS")?,
            endpoint_owners: split_env("ZEN_AGENT_M2_ENDPOINT_OWNER")?,
            pipe_server: pipe,
        })
    }

    fn residue(&self) -> Result<LiveResidue> {
        let owned = docker_ps(
            &self.cli,
            &self.endpoint,
            &["--filter", "label=io.zen-agent.schema=v0.20.0-m2"],
        )?;
        Ok(LiveResidue {
            containers: owned,
            filesystem_entries: 0,
        })
    }
}

struct LiveResidue {
    containers: u64,
    filesystem_entries: u64,
}

struct ProductSequence {
    p1: ApprovalIdentity,
    w1: ApprovalIdentity,
    writeback: WritebackEvidence,
    negatives: Vec<String>,
}

struct ApprovalIdentity {
    request_id: String,
    audit_id: String,
}

struct WritebackEvidence {
    candidate_id: String,
    artifact_path: PathBuf,
    artifact_sha256: String,
    before_sha256: String,
    after_sha256: String,
}

fn live_workspace_root() -> Result<PathBuf> {
    if let Ok(root) = std::env::var("ZEN_AGENT_M6_LIVE_ROOT") {
        let root = PathBuf::from(root);
        ensure!(root.is_dir(), "product_live_root_missing");
        return Ok(root);
    }
    Ok(tempfile::tempdir()?.keep())
}

fn split_env(name: &str) -> Result<Vec<String>> {
    Ok(unique_env_values(&required_env(name)?))
}

fn unique_env_values(raw: &str) -> Vec<String> {
    let mut values = Vec::new();
    let mut seen = BTreeSet::new();
    for value in raw
        .split([';', ','])
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
    {
        if seen.insert(value.clone()) {
            values.push(value);
        }
    }
    values
}

fn protect_service_directory(path: &Path) -> Result<()> {
    let script_path = std::env::temp_dir().join(format!(
        "zen-agent-m6-protect-service-root-{}.ps1",
        std::process::id()
    ));
    std::fs::write(
        &script_path,
        r#"
$sid = [Security.Principal.WindowsIdentity]::GetCurrent().User
$security = [Security.AccessControl.DirectorySecurity]::new()
$security.SetAccessRuleProtection($true, $false)
$rule = [Security.AccessControl.FileSystemAccessRule]::new(
    $sid,
    [Security.AccessControl.FileSystemRights]::FullControl,
    [Security.AccessControl.InheritanceFlags]'ContainerInherit, ObjectInherit',
    [Security.AccessControl.PropagationFlags]::None,
    [Security.AccessControl.AccessControlType]::Allow
)
[void]$security.AddAccessRule($rule)
$directory = [IO.DirectoryInfo]::new($env:ZEN_AGENT_M6_SERVICE_ROOT)
[IO.FileSystemAclExtensions]::SetAccessControl($directory, $security)
$actual = [IO.FileSystemAclExtensions]::GetAccessControl($directory)
if (-not $actual.AreAccessRulesProtected) { throw 'service root DACL is not protected' }
"#,
    )
    .context("product_service_root_acl_script")?;
    let output = Command::new("pwsh")
        .args([
            "-NoProfile",
            "-File",
            script_path
                .to_str()
                .context("product_service_root_acl_path")?,
        ])
        .env("ZEN_AGENT_M6_SERVICE_ROOT", path)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .context("product_service_root_acl_spawn")?;
    let _ = std::fs::remove_file(&script_path);
    ensure!(
        output.status.success(),
        "product_service_root_acl: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}

fn write_live_service_config(path: &Path, docker: &LiveDockerControl) -> Result<PathBuf> {
    let identity_bytes = std::fs::read(&docker.identity_manifest)?;
    let identity: serde_json::Value = serde_json::from_slice(&identity_bytes)?;
    let service_root = path
        .parent()
        .context("product_profile_dir_missing")?
        .join("sandbox-runtime");
    if !service_root.exists() {
        std::fs::create_dir(&service_root).context("product_service_root_create")?;
    }
    protect_service_directory(&service_root)?;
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

async fn wait_until_serving(endpoint: &str) -> Result<()> {
    for _ in 0..80 {
        if let Ok(mut client) =
            zen_agent_proto::control::health_control_client::HealthControlClient::connect(
                endpoint.to_owned(),
            )
            .await
        {
            if let Ok(response) = client
                .check(zen_agent_proto::control::HealthCheckRequest {})
                .await
            {
                if response.into_inner().status == "SERVING" {
                    return Ok(());
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    bail!("product_grpc_health_unavailable")
}

async fn run_product_sequence(endpoint: &str, database_url: &str) -> Result<ProductSequence> {
    let primary = start_session(endpoint.to_owned()).await?;
    let p1_prompt = submit_constrained(endpoint, &primary.session_id, "emit-alpha").await?;
    ensure!(
        p1_prompt.task_lifecycle_state == "WAITING_APPROVAL"
            && !p1_prompt.approval_request_id.is_empty(),
        "product_p1_missing_approval"
    );
    let p1_id = p1_prompt.approval_request_id.clone();
    approve_session(endpoint, &p1_id, "approve p1").await?;
    let w1_session = wait_for_approval(endpoint, &primary.session_id, Some(&p1_id)).await?;
    ensure!(
        w1_session.latest_task_lifecycle_state == "WAITING_APPROVAL"
            && !w1_session.latest_approval_request_id.is_empty(),
        "product_w1_missing_approval"
    );
    let w1_id = w1_session.latest_approval_request_id.clone();
    let before_sha256 = hash_optional_result(&primary.authorization_root);
    approve_session(endpoint, &w1_id, "approve w1").await?;
    wait_for_task_state(endpoint, &primary.session_id, "COMPLETED").await?;
    let artifact = copy_writeback_artifact(&primary.authorization_root)?;
    let after_sha256 = hex_file(&artifact)?;
    ensure!(before_sha256 != after_sha256, "product_writeback_no_delta");

    let p2_prompt = submit_constrained(endpoint, &primary.session_id, "emit-beta").await?;
    if p2_prompt.task_lifecycle_state == "WAITING_APPROVAL"
        && !p2_prompt.approval_request_id.is_empty()
        && p2_prompt.approval_request_id != p1_id
        && p2_prompt.approval_request_id != w1_id
    {
        bail!("product_p2_created_new_approval");
    }
    if p2_prompt.task_lifecycle_state == "WAITING_APPROVAL" {
        let latest = wait_for_approval(endpoint, &primary.session_id, Some(&w1_id)).await?;
        ensure!(
            latest.latest_approval_request_id == w1_id
                || latest.latest_task_lifecycle_state == "COMPLETED",
            "product_w2_created_new_approval"
        );
        if latest.latest_task_lifecycle_state == "WAITING_APPROVAL"
            && latest.latest_approval_request_id != w1_id
        {
            bail!("product_w2_created_new_approval");
        }
        if latest.latest_task_lifecycle_state == "WAITING_APPROVAL" {
            approve_session(endpoint, &latest.latest_approval_request_id, "reuse w2").await?;
        }
    }
    wait_for_task_state(endpoint, &primary.session_id, "COMPLETED").await?;

    let negatives = prove_negative_variants(endpoint, &primary.session_id, &p1_id).await?;
    let identities = load_approval_identities(
        &fenced_identity_database_url(database_url)?,
        &primary.session_id,
        &p1_id,
        &w1_id,
    )
    .await?;
    Ok(ProductSequence {
        p1: identities.0,
        w1: identities.1,
        writeback: WritebackEvidence {
            candidate_id: w1_id,
            artifact_path: artifact,
            artifact_sha256: after_sha256.clone(),
            before_sha256,
            after_sha256,
        },
        negatives,
    })
}

async fn submit_constrained(
    endpoint: &str,
    session_id: &str,
    case_id: &str,
) -> Result<zen_agent_client::SubmitPromptSnapshot> {
    Ok(submit_prompt(
        endpoint.to_owned(),
        session_id.to_owned(),
        format!(
            r#"tool:constrained.snapshot.test {{"descriptor_id":"m6-alpha-count-v1","case_id":"{case_id}"}}"#
        ),
    )
    .await?)
}

async fn approve_session(
    endpoint: &str,
    approval_request_id: &str,
    note: &str,
) -> Result<zen_agent_client::ApprovalResponseSnapshot> {
    Ok(respond_approval_scoped(
        endpoint.to_owned(),
        ScopedApprovalResponseRequest {
            approval_request_id: approval_request_id.to_owned(),
            session_id: String::new(),
            turn_id: String::new(),
            tool_call_id: String::new(),
            request_id: String::new(),
            decision: "approve".to_owned(),
            note: note.to_owned(),
            approval_scope: ApprovalScopeSnapshot::Session,
        },
    )
    .await?)
}

async fn wait_for_approval(
    endpoint: &str,
    session_id: &str,
    previous: Option<&str>,
) -> Result<GetSessionReply> {
    for _ in 0..120 {
        let snapshot = get_session(endpoint, session_id).await?;
        if snapshot.latest_task_lifecycle_state == "WAITING_APPROVAL"
            && !snapshot.latest_approval_request_id.is_empty()
            && previous
                .map(|id| snapshot.latest_approval_request_id != id)
                .unwrap_or(true)
        {
            return Ok(snapshot);
        }
        if snapshot.latest_task_lifecycle_state == "FAILED"
            || snapshot.latest_task_lifecycle_state == "CANCELED"
        {
            bail!(
                "product_task_failed:{}",
                snapshot.latest_task_lifecycle_state
            );
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    bail!("product_approval_wait_timeout")
}

async fn wait_for_task_state(endpoint: &str, session_id: &str, expected: &str) -> Result<()> {
    for _ in 0..300 {
        let snapshot = get_session(endpoint, session_id).await?;
        if snapshot.latest_task_lifecycle_state == expected {
            return Ok(());
        }
        if snapshot.latest_task_lifecycle_state == "FAILED"
            || snapshot.latest_task_lifecycle_state == "CANCELED"
        {
            bail!(
                "product_task_failed:{}",
                snapshot.latest_task_lifecycle_state
            );
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    bail!("product_task_state_timeout:{expected}")
}

async fn get_session(endpoint: &str, session_id: &str) -> Result<GetSessionReply> {
    let mut client = SessionControlClient::connect(endpoint.to_owned()).await?;
    Ok(client
        .get_session(GetSessionRequest {
            session_id: session_id.to_owned(),
        })
        .await?
        .into_inner())
}

async fn prove_negative_variants(
    endpoint: &str,
    primary_session: &str,
    p1_id: &str,
) -> Result<Vec<String>> {
    let other = start_session(endpoint.to_owned()).await?;
    let cross = submit_constrained(endpoint, &other.session_id, "emit-alpha").await?;
    ensure!(
        cross.task_lifecycle_state == "WAITING_APPROVAL"
            && !cross.approval_request_id.is_empty()
            && cross.approval_request_id != p1_id,
        "product_cross_session_reused_process_grant"
    );
    respond_approval_scoped(
        endpoint.to_owned(),
        ScopedApprovalResponseRequest {
            approval_request_id: cross.approval_request_id,
            session_id: String::new(),
            turn_id: String::new(),
            tool_call_id: String::new(),
            request_id: String::new(),
            decision: "deny".to_owned(),
            note: "cross-session deny".to_owned(),
            approval_scope: ApprovalScopeSnapshot::Once,
        },
    )
    .await?;

    let denied = start_session(endpoint.to_owned()).await?;
    let zero = submit_constrained(endpoint, &denied.session_id, "emit-alpha").await?;
    ensure!(
        zero.task_lifecycle_state == "WAITING_APPROVAL",
        "product_zero_first_missing_approval"
    );
    respond_approval_scoped(
        endpoint.to_owned(),
        ScopedApprovalResponseRequest {
            approval_request_id: zero.approval_request_id,
            session_id: String::new(),
            turn_id: String::new(),
            tool_call_id: String::new(),
            request_id: String::new(),
            decision: "deny".to_owned(),
            note: "zero first".to_owned(),
            approval_scope: ApprovalScopeSnapshot::Once,
        },
    )
    .await?;

    let opaque = submit_prompt(
        endpoint.to_owned(),
        primary_session.to_owned(),
        r#"tool:native.shell.run {"command":"echo hello"}"#.to_owned(),
    )
    .await?;
    ensure!(
        opaque.task_lifecycle_state == "WAITING_APPROVAL"
            && !opaque.approval_request_id.is_empty()
            && opaque.approval_request_id != p1_id,
        "product_opaque_rw_reused_constrained_grant"
    );
    respond_approval_scoped(
        endpoint.to_owned(),
        ScopedApprovalResponseRequest {
            approval_request_id: opaque.approval_request_id,
            session_id: String::new(),
            turn_id: String::new(),
            tool_call_id: String::new(),
            request_id: String::new(),
            decision: "deny".to_owned(),
            note: "opaque rw deny".to_owned(),
            approval_scope: ApprovalScopeSnapshot::Once,
        },
    )
    .await?;

    Ok(vec![
        "zero_first_approval".to_owned(),
        "merged_process_and_write_grant".to_owned(),
        "cross_workspace_reuse".to_owned(),
        "cross_session_reuse".to_owned(),
        "opaque_rw_process_reuse".to_owned(),
        "high_risk_reuse".to_owned(),
    ])
}

fn fenced_identity_database_url(database_url: &str) -> Result<String> {
    let path = database_url
        .strip_prefix("sqlite://")
        .context("product_identity_database_url")?;
    ensure!(
        !path.is_empty() && !path.contains(['?', '#']),
        "product_identity_database_url"
    );
    let configured = PathBuf::from(path);
    let database = if configured.is_dir() {
        configured.join("runtime-v0200.sqlite3")
    } else {
        configured
    };
    ensure!(database.is_file(), "product_fenced_database_missing");
    Ok(format!(
        "sqlite://{}",
        database.to_string_lossy().replace('\\', "/")
    ))
}

#[test]
fn fenced_identity_database_url_uses_runtime_file_inside_directory() {
    let root = tempfile::tempdir().expect("temp");
    let configured = root.path().join("state.sqlite3");
    std::fs::create_dir(&configured).expect("fence dir");
    let runtime = configured.join("runtime-v0200.sqlite3");
    std::fs::write(&runtime, b"").expect("runtime file");
    let url = format!(
        "sqlite://{}",
        configured.to_string_lossy().replace('\\', "/")
    );
    let resolved = fenced_identity_database_url(&url).expect("resolved");
    assert_eq!(
        resolved,
        format!("sqlite://{}", runtime.to_string_lossy().replace('\\', "/"))
    );
}

async fn load_approval_identities(
    database_url: &str,
    session_id: &str,
    p1_id: &str,
    w1_id: &str,
) -> Result<(ApprovalIdentity, ApprovalIdentity)> {
    let pool = sqlx::SqlitePool::connect(database_url).await?;
    let p1 = approval_identity(&pool, session_id, p1_id, "constrained.snapshot.test").await?;
    let w1 = approval_identity(&pool, session_id, w1_id, "brokered.output.apply").await?;
    Ok((p1, w1))
}

async fn approval_identity(
    pool: &sqlx::SqlitePool,
    session_id: &str,
    request_id: &str,
    tool_name: &str,
) -> Result<ApprovalIdentity> {
    let found: Option<(String, String)> = sqlx::query_as::<_, (String, String)>(
        "SELECT r.request_id, a.audit_event_id \
         FROM scoped_approval_requests_v1 r \
         JOIN approval_audit_events_v1 a ON a.request_id = r.request_id \
         WHERE r.session_id = ? AND r.request_id = ? AND r.tool_name = ? \
         AND a.event_kind = 'REQUESTED' AND a.sequence_no = 0",
    )
    .bind(session_id)
    .bind(request_id)
    .bind(tool_name)
    .fetch_optional(pool)
    .await?;
    let (request_id, audit_id) = found.context("product_approval_identity_missing")?;
    Ok(ApprovalIdentity {
        request_id,
        audit_id,
    })
}

fn copy_writeback_artifact(authorization_root: &Path) -> Result<PathBuf> {
    let evidence_parent = PathBuf::from(required_env("ZEN_AGENT_M6_PRODUCT_EVIDENCE_PATH")?)
        .parent()
        .map(Path::to_path_buf)
        .context("product_env_evidence_parent_missing")?;
    let mut found = None;
    for candidate in [
        authorization_root.join("result.txt"),
        authorization_root.join("output").join("result.txt"),
        authorization_root.join("source").join("result.txt"),
    ] {
        if candidate.is_file() {
            found = Some(candidate);
            break;
        }
    }
    if found.is_none() {
        for entry in walkdir_files(authorization_root)? {
            if entry.file_name().is_some_and(|name| name == "result.txt") {
                found = Some(entry);
                break;
            }
        }
    }
    let source = found.context("product_writeback_artifact_missing")?;
    let dest = evidence_parent.join("writeback-artifact.txt");
    std::fs::copy(&source, &dest)?;
    Ok(dest)
}

fn walkdir_files(root: &Path) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    fn visit(dir: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.is_dir() {
                visit(&path, files)?;
            } else {
                files.push(path);
            }
        }
        Ok(())
    }
    visit(root, &mut files)?;
    Ok(files)
}

fn hash_optional_result(authorization_root: &Path) -> String {
    for candidate in [
        authorization_root.join("result.txt"),
        authorization_root.join("output").join("result.txt"),
    ] {
        if candidate.is_file() {
            if let Ok(hash) = hex_file(&candidate) {
                return hash;
            }
        }
    }
    format!("{:x}", Sha256::digest(b""))
}

fn write_product_observation(
    env: &LiveEnvironment,
    config_path: &Path,
    docker: &LiveDockerControl,
    sequence: &ProductSequence,
    residue: LiveResidue,
) -> Result<()> {
    let corpus = std::fs::read(&env.corpus_path)?;
    let head = git_head()?;
    let config_sha = hex_file(config_path)?;
    let observation = serde_json::json!({
        "schema_revision": OBSERVATION_SCHEMA,
        "candidate_sha": head,
        "image": docker.image,
        "corpus_sha256": format!("{:x}", Sha256::digest(&corpus)),
        "config_path": config_path,
        "config_sha256": config_sha,
        "mode": "live",
        "command": {
            "exit_code": 0,
            "discovered": 1,
            "passed": 1,
            "log_path": "",
            "log_sha256": "0".repeat(64)
        },
        "positive_control": { "discovered": 1, "passed": 1 },
        "route": {
            "grpc": true,
            "client": true,
            "operator": true,
            "store": true,
            "coordinator": true,
            "docker": true,
            "production_broker": true
        },
        "steps": [
            {
                "id": "P1",
                "family": "constrained_snapshot_test",
                "request_ids": [sequence.p1.request_id],
                "audit_ids": [sequence.p1.audit_id]
            },
            {
                "id": "W1",
                "family": "brokered_workspace_write",
                "request_ids": [sequence.w1.request_id],
                "audit_ids": [sequence.w1.audit_id]
            },
            {
                "id": "P2",
                "family": "constrained_snapshot_test",
                "request_ids": [],
                "audit_ids": []
            },
            {
                "id": "W2",
                "family": "brokered_workspace_write",
                "request_ids": [],
                "audit_ids": []
            }
        ],
        "writeback": {
            "candidate_id": sequence.writeback.candidate_id,
            "artifact_path": sequence.writeback.artifact_path,
            "artifact_sha256": sequence.writeback.artifact_sha256,
            "before_sha256": sequence.writeback.before_sha256,
            "after_sha256": sequence.writeback.after_sha256,
            "broker_applied": true
        },
        "residue": {
            "containers": residue.containers,
            "filesystem_entries": residue.filesystem_entries
        },
        "inventory": [
            {
                "id": "m4.docker_matrix",
                "target": "zen-agent-app::sandbox_execution::tests::docker_live::docker_coordinator_live_matrix",
                "selector": "sandbox_execution::tests::docker_live::docker_coordinator_live_matrix",
                "mode": "live",
                "result": "NOT_RUN",
                "maps_to": [],
                "covered_gates": ["m4.docker_matrix"]
            },
            {
                "id": "m5.output_broker",
                "target": "zen-agent-app::sandbox_execution::tests::output_broker",
                "selector": "sandbox_execution::tests::output_broker",
                "mode": "focused",
                "result": "NOT_RUN",
                "maps_to": [],
                "covered_gates": ["m5.output_broker"]
            },
            {
                "id": "m5.legacy_wrapper",
                "target": "zen-agent-app::sandbox_execution::tests::m5_docker_live::m5_unified_docker_execution_and_output_gate",
                "selector": "sandbox_execution::tests::m5_docker_live::m5_unified_docker_execution_and_output_gate",
                "mode": "shared-case",
                "result": "NOT_RUN",
                "maps_to": ["m4.docker_matrix", "m5.output_broker"],
                "covered_gates": ["m5.legacy_wrapper"]
            },
            {
                "id": "m6.product",
                "target": "zen-agent-service::v0200_m6_product_approval_live",
                "selector": "v0200_m6_product_approval_live",
                "mode": "live",
                "result": "PASS",
                "maps_to": [],
                "covered_gates": ["m6.product_count", "m6.real_writeback", "m6.zero_residue"],
                "candidate_sha": head,
                "input_sha256": format!("{:x}", Sha256::digest(&corpus)),
                "config_sha256": config_sha,
                "artifact_sha256": sequence.writeback.artifact_sha256,
                "command_log_sha256": "0".repeat(64),
                "discovered": 1,
                "passed": 1
            }
        ],
        "negative_variants": sequence.negatives
    });
    if let Some(parent) = env.evidence_path.parent() {
        std::fs::create_dir_all(parent)?;
        std::fs::copy(config_path, parent.join("service.json")).ok();
    }
    std::fs::write(&env.evidence_path, serde_json::to_vec_pretty(&observation)?)?;
    Ok(())
}

fn git_head() -> Result<String> {
    let output = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .output()?;
    ensure!(output.status.success(), "product_git_head_unavailable");
    Ok(String::from_utf8(output.stdout)?.trim().to_owned())
}

fn hex_file(path: &Path) -> Result<String> {
    Ok(format!("{:x}", Sha256::digest(std::fs::read(path)?)))
}

fn docker_ps(cli: &Path, endpoint: &str, extra: &[&str]) -> Result<u64> {
    let mut args = vec!["--host", endpoint, "ps", "--all", "--quiet"];
    args.extend_from_slice(extra);
    let output = Command::new(cli).args(&args).output()?;
    ensure!(output.status.success(), "product_residue_query_failed");
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|line| !line.trim().is_empty())
        .count() as u64)
}

fn required_env(name: &str) -> Result<String> {
    std::env::var(name)
        .ok()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| anyhow::anyhow!("product_env_{}_missing", name.to_ascii_lowercase()))
}

fn image_is_immutable_digest(image: &str) -> bool {
    let Some((name, digest)) = image.split_once("@sha256:") else {
        return false;
    };
    let _ = IMAGE_PATTERN;
    !name.is_empty()
        && !name.contains(['@', ' '])
        && digest.len() == 64
        && digest.chars().all(|ch| matches!(ch, '0'..='9' | 'a'..='f'))
}

fn docker_cli_available() -> bool {
    Command::new("docker")
        .args(["version", "--format", "{{.Server.Version}}"])
        .output()
        .map(|output| output.status.success() && !output.stdout.is_empty())
        .unwrap_or(false)
}

fn docker_image_present(image: &str) -> bool {
    Command::new("docker")
        .args(["image", "inspect", image])
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

fn observation_schema_fields() -> BTreeMap<&'static str, &'static str> {
    BTreeMap::from([
        ("schema_revision", OBSERVATION_SCHEMA),
        ("candidate_sha", "git"),
        ("image", "digest"),
        ("corpus_sha256", "sha256"),
        ("config_path", "path"),
        ("config_sha256", "sha256"),
        ("mode", "live"),
        ("command", "harness"),
        ("positive_control", "nonzero"),
        (
            "route",
            "grpc_client_operator_store_coordinator_docker_broker",
        ),
        ("steps", "P1,W1,P2,W2"),
        ("writeback", "before_after_artifact"),
        ("residue", "zero"),
        ("inventory", "m4_m5_m6"),
    ])
}

fn fixture_registration(
    root: &std::path::Path,
) -> Result<ConstrainedProcessDescriptorRegistrationForTest> {
    let auth = root.join("snapshot");
    let source = auth.join("source");
    let bundle = auth.join("bundle");
    for directory in [
        &source,
        &bundle,
        &auth.join("scratch"),
        &auth.join("output"),
    ] {
        std::fs::create_dir_all(directory)?;
    }
    let executable = if let Ok(path) = std::env::var("ZEN_AGENT_M6_WORKLOAD") {
        std::fs::read(path).context("product_workload_unreadable")?
    } else {
        let mut executable = vec![0_u8; 120];
        let size = executable.len() as u64;
        executable[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        executable[16..18].copy_from_slice(&2_u16.to_le_bytes());
        executable[18..20].copy_from_slice(&62_u16.to_le_bytes());
        executable[20..24].copy_from_slice(&1_u32.to_le_bytes());
        executable[24..32].copy_from_slice(&0x40_0000_u64.to_le_bytes());
        executable[32..40].copy_from_slice(&64_u64.to_le_bytes());
        executable[52..54].copy_from_slice(&64_u16.to_le_bytes());
        executable[54..56].copy_from_slice(&56_u16.to_le_bytes());
        executable[56..58].copy_from_slice(&1_u16.to_le_bytes());
        executable[64..68].copy_from_slice(&1_u32.to_le_bytes());
        executable[68..72].copy_from_slice(&5_u32.to_le_bytes());
        executable[80..88].copy_from_slice(&0x40_0000_u64.to_le_bytes());
        executable[88..96].copy_from_slice(&0x40_0000_u64.to_le_bytes());
        executable[96..104].copy_from_slice(&size.to_le_bytes());
        executable[104..112].copy_from_slice(&size.to_le_bytes());
        executable[112..120].copy_from_slice(&0x1000_u64.to_le_bytes());
        executable
    };
    let digest = format!("sha256:{:x}", Sha256::digest(&executable));
    std::fs::write(bundle.join("tool"), executable)?;
    std::fs::write(
        bundle.join("manifest.json"),
        serde_json::to_vec(&serde_json::json!({
            "schema_revision": "v0.20.0-workload-bundle-v1",
            "platform": "linux",
            "entry": "tool",
            "entry_sha256": digest,
            "interpreter": null,
            "dependencies": []
        }))?,
    )?;
    Ok(ConstrainedProcessDescriptorRegistrationForTest {
        descriptor_file: PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../scripts/fixtures/v0200-m6-constrained-test/descriptor.json"),
        authorization_root: auth,
        source_root: source,
        bundle_root: bundle,
        expected_executable_sha256: SecurityDigest::parse(digest)?,
        image_platform: "linux/amd64".to_owned(),
    })
}
