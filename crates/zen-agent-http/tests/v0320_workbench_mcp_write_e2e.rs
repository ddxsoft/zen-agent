//! v0.32.0 Workbench end-to-end acceptance suite for MCP stdio write governance.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use async_trait::async_trait;
use reqwest::{Client, Method, StatusCode};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use tokio::net::TcpListener;
use zen_agent_adapters::{McpStdioClient, SqliteRuntimeStateStore};
use zen_agent_app::{
    stdio_mcp_trust_policy_for_test, McpOperatorConfigCatalogInput, McpOperatorConfigInput,
    RespondApprovalOptions, RuntimeBuilder, SubmitPromptInput, TrustedIngressContext,
    ZenAgentApp,
};
use zen_agent_domain::{
    ApprovalScope, BackendGeneration, BackendHealth, BackendKind, BoundedStdioExchange,
    BoundedStdioReply, CapabilitySet, ExecutionMode, PreparedResourceBinding,
    PreparedSandboxEvidence, ProcessSessionHandle, ProcessSessionId, ReconcileOutcome,
    ReconcileRequest, SandboxArtifactIdentity, SandboxAttestation, SandboxControl,
    SandboxErrorCode, SandboxExecRequest, SandboxExecResult, SandboxExecutionPlan, SandboxLease,
    SandboxPrepareRequest, SandboxRuntimeError, SandboxStartupReconcileReport,
    SandboxStartupReconcileRequest, SandboxTermination,
};
use zen_agent_http::workbench::{router, WorkbenchConfig, WorkbenchState};
use zen_agent_ports::{
    ApprovalAuthorityStorePort, ExternalSourceTrustPolicyStorePort, SandboxRuntimePort,
};

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const ALLOWED_ORIGIN: &str = "http://127.0.0.1:5173";
const SERVER_ID: &str = "writer";
const SECRET_OUTPUT: &str = "ghp_abcdefghijklmnopqrstuvwxyz0123456789";
const SECRET_INPUT: &str = "sk-input-secret-value-0123456789";

fn docker_controls() -> CapabilitySet {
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
    ])
}

fn create_linux_write_bundle(workspace: &Path) -> Result<String> {
    let relative_dir = "bundles/writer";
    let bundle = workspace.join(relative_dir);
    std::fs::create_dir_all(&bundle)?;
    let mut elf = vec![0_u8; 120];
    elf[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    elf[16..18].copy_from_slice(&2_u16.to_le_bytes());
    elf[18..20].copy_from_slice(&62_u16.to_le_bytes());
    elf[20..24].copy_from_slice(&1_u32.to_le_bytes());
    elf[24..32].copy_from_slice(&0x40_0000_u64.to_le_bytes());
    elf[32..40].copy_from_slice(&64_u64.to_le_bytes());
    elf[52..54].copy_from_slice(&64_u16.to_le_bytes());
    elf[54..56].copy_from_slice(&56_u16.to_le_bytes());
    elf[56..58].copy_from_slice(&1_u16.to_le_bytes());
    elf[64..68].copy_from_slice(&1_u32.to_le_bytes());
    elf[68..72].copy_from_slice(&5_u32.to_le_bytes());
    elf[80..88].copy_from_slice(&0x40_0000_u64.to_le_bytes());
    elf[88..96].copy_from_slice(&0x40_0000_u64.to_le_bytes());
    elf[96..104].copy_from_slice(&120_u64.to_le_bytes());
    elf[104..112].copy_from_slice(&120_u64.to_le_bytes());
    elf[112..120].copy_from_slice(&0x1000_u64.to_le_bytes());
    std::fs::write(bundle.join("server"), &elf)?;
    let entry_sha = format!("sha256:{:x}", Sha256::digest(&elf));
    std::fs::write(
        bundle.join("manifest.json"),
        serde_json::to_vec(&json!({
            "schema_revision": "v0.20.0-workload-bundle-v1",
            "platform": "linux",
            "entry": "server",
            "entry_sha256": entry_sha,
            "interpreter": null,
            "dependencies": []
        }))?,
    )?;
    Ok(format!("{relative_dir}/server"))
}

fn write_config(command: &str) -> McpOperatorConfigInput {
    McpOperatorConfigInput {
        server_id: SERVER_ID.to_owned(),
        display_name: "Workspace Writer".to_owned(),
        enabled: true,
        transport: "stdio".to_owned(),
        command: Some(command.to_owned()),
        args: vec!["--stdio".to_owned()],
        timeout_secs: 5,
        connect_timeout_secs: 2,
        request_timeout_secs: 2,
        tool_execution_timeout_secs: 30,
        max_response_bytes: 65_536,
        startup_policy: "manual".to_owned(),
        allowed_tool_names: vec!["read_doc".to_owned(), "write_doc".to_owned()],
        allowed_mutation_tools: vec!["write_doc".to_owned()],
        mutation_risk_class: Some("write_workspace".to_owned()),
        mutation_scope: Some("docs/out".to_owned()),
        mutation_grant_ttl_secs: 86_400,
        mutation_max_input_bytes: 65_536,
        mutation_max_output_bytes: 65_536,
        read_only: false,
        trust_state: Some("trusted".to_owned()),
        ..Default::default()
    }
}

fn trust_policy() -> zen_agent_domain::ExternalSourceTrustPolicy {
    stdio_mcp_trust_policy_for_test(
        "00000000-0000-0000-0000-000000000750",
        &format!("mcp.{SERVER_ID}"),
    )
    .unwrap()
}

struct ScriptedDockerRuntime {
    write_doc_read_only_hint: Option<bool>,
    tool_calls: Mutex<Vec<String>>,
}

impl ScriptedDockerRuntime {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            write_doc_read_only_hint: Some(false),
            tool_calls: Mutex::new(Vec::new()),
        })
    }

    fn with_write_doc_read_only_hint(mut self: Arc<Self>, hint: Option<bool>) -> Arc<Self> {
        Arc::get_mut(&mut self).unwrap().write_doc_read_only_hint = hint;
        self
    }

    fn attestation(&self) -> SandboxAttestation {
        SandboxAttestation::new(
            BackendKind::Docker,
            "test-backend-v1".to_owned(),
            docker_controls(),
            None,
            BackendGeneration::new(1).unwrap(),
            Vec::new(),
        )
        .unwrap()
    }

    fn tool_calls(&self) -> Vec<String> {
        self.tool_calls.lock().unwrap().clone()
    }

    fn build_reply(&self, payload: &[u8]) -> Result<Vec<u8>, SandboxRuntimeError> {
        let text = String::from_utf8_lossy(payload);
        let mut output = Vec::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let Ok(request) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            let Some(method) = request.get("method").and_then(Value::as_str) else {
                continue;
            };
            let Some(id) = request.get("id") else {
                continue;
            };
            let result = match method {
                "initialize" => json!({
                    "protocolVersion": "2024-11-05",
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "scripted-writer", "version": "1"}
                }),
                "ping" => json!({}),
                "tools/list" => json!({
                    "tools": [
                        {
                            "name": "read_doc",
                            "description": "Read a document",
                            "inputSchema": {"type": "object"},
                            "annotations": {"readOnlyHint": true}
                        },
                        {
                            "name": "write_doc",
                            "description": "Write a document",
                            "inputSchema": {"type": "object"},
                            "annotations": {"readOnlyHint": self.write_doc_read_only_hint}
                        }
                    ]
                }),
                "tools/call" => {
                    let raw_name = request
                        .pointer("/params/name")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned();
                    self.tool_calls.lock().unwrap().push(raw_name.clone());
                    json!({
                        "content": [{
                            "type": "text",
                            "text": format!("{raw_name} ok {SECRET_OUTPUT}"),
                        }],
                        "isError": false
                    })
                }
                _ => return Err(SandboxRuntimeError::from_code(
                    SandboxErrorCode::BackendUnavailable,
                )),
            };
            let response = json!({"jsonrpc": "2.0", "id": id, "result": result});
            output.extend_from_slice(response.to_string().as_bytes());
            output.push(b'\n');
        }
        if output.is_empty() {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::BackendUnavailable,
            ));
        }
        Ok(output)
    }
}

#[async_trait]
impl SandboxRuntimePort for ScriptedDockerRuntime {
    async fn probe(
        &self,
        _request: zen_agent_domain::SandboxProbeRequest,
    ) -> Result<SandboxAttestation, SandboxRuntimeError> {
        Ok(self.attestation())
    }

    async fn prepare(
        &self,
        plan: SandboxExecutionPlan,
        request: SandboxPrepareRequest,
    ) -> Result<SandboxLease, SandboxRuntimeError> {
        let resources = plan
            .approved_resource_bindings()
            .into_iter()
            .enumerate()
            .map(|(index, binding)| {
                PreparedResourceBinding::new(binding.clone(), format!("scripted-handle-{index}"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let attestation = self.attestation();
        let evidence = PreparedSandboxEvidence::new(
            &plan,
            &attestation,
            request,
            SandboxArtifactIdentity::parse(format!(
                "scripted-artifact-{}",
                uuid::Uuid::new_v4()
            ))
            .map_err(|_| {
                SandboxRuntimeError::from_code(SandboxErrorCode::BackendUnavailable)
            })?,
            Vec::new(),
            resources,
        )?;
        Ok(SandboxLease::prepared(evidence))
    }

    async fn activate_one_shot(
        &self,
        _lease: &mut SandboxLease,
        _request: SandboxExecRequest,
    ) -> Result<SandboxExecResult, SandboxRuntimeError> {
        Err(SandboxRuntimeError::from_code(
            SandboxErrorCode::BackendUnavailable,
        ))
    }

    async fn collect_successful_output_candidate(
        &self,
        _lease: &mut SandboxLease,
    ) -> Result<Option<zen_agent_domain::BrokeredOutputCandidateEvidence>, SandboxRuntimeError>
    {
        Ok(None)
    }

    async fn activate_process_session(
        &self,
        lease: &mut SandboxLease,
        request: SandboxExecRequest,
    ) -> Result<ProcessSessionHandle, SandboxRuntimeError> {
        lease.authorize_activation(ExecutionMode::ProcessSession, &request)?;
        lease.mark_running()?;
        let max_reply = lease
            .prepared_evidence()
            .activation()
            .max_output_bytes()
            .min(65_536);
        ProcessSessionHandle::from_running_lease(
            ProcessSessionId::new(),
            lease,
            "scripted-session".to_owned(),
            OffsetDateTime::now_utc(),
            1_048_576,
            max_reply,
        )
    }

    async fn exchange(
        &self,
        _session: &ProcessSessionHandle,
        request: BoundedStdioExchange,
    ) -> Result<BoundedStdioReply, SandboxRuntimeError> {
        let reply = self.build_reply(request.payload())?;
        let max_reply = request.max_reply_bytes();
        BoundedStdioReply::new(reply, false, max_reply)
    }

    async fn terminate(
        &self,
        lease: &mut SandboxLease,
    ) -> Result<SandboxTermination, SandboxRuntimeError> {
        Ok(lease.mark_terminated())
    }

    async fn reconcile(
        &self,
        _request: ReconcileRequest,
    ) -> Result<ReconcileOutcome, SandboxRuntimeError> {
        Ok(ReconcileOutcome::NotFound)
    }

    async fn reconcile_startup(
        &self,
        request: SandboxStartupReconcileRequest,
    ) -> Result<SandboxStartupReconcileReport, SandboxRuntimeError> {
        SandboxStartupReconcileReport::new(&request, Vec::new(), 0, 0, 0, 0)
    }

    async fn health(&self) -> BackendHealth {
        BackendHealth::Ready(self.attestation())
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    app: ZenAgentApp,
    client: Client,
    addr: SocketAddr,
    state: WorkbenchState,
    server: tokio::task::JoinHandle<std::io::Result<()>>,
    store: SqliteRuntimeStateStore,
    workspace: PathBuf,
}

impl Fixture {
    async fn new(runtime: Option<Arc<ScriptedDockerRuntime>>) -> Result<Self> {
        let dir = tempfile::tempdir()?;
        let workspace = dir.path().join("workspace");
        std::fs::create_dir_all(workspace.join("docs/out"))?;
        let command = create_linux_write_bundle(&workspace)?;
        let database = dir.path().join("runtime.sqlite3");
        let database_url = format!(
            "sqlite://{}",
            database.to_string_lossy().replace('\\', "/")
        );
        let ttl = zen_agent_domain::ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
        let store = SqliteRuntimeStateStore::connect_v0200_fenced(&database, ttl.clone()).await?;
        store.upsert_trust_policy(trust_policy()).await?;
        let mcp_client = Arc::new(McpStdioClient::fake_for_test(
            SERVER_ID,
            Vec::new(),
            Vec::new(),
        ));
        let mut builder = RuntimeBuilder::sqlite_defaults()
            .with_database_url(database_url.clone())
            .with_sqlite_runtime_state_store(store.clone())
            .with_workspace_root(workspace.clone())
            .with_mcp_client(mcp_client)
            .with_external_source_trust_policy_store(Arc::new(store.clone()))
            .with_mcp_operator_store(Arc::new(store.clone()))
            .with_mcp_tool_grant_store(Arc::new(store.clone()))
            .with_mcp_operator_config_catalog(McpOperatorConfigCatalogInput {
                configs: vec![write_config(&command)],
                errors: Vec::new(),
            });
        if let Some(runtime) = &runtime {
            let authority: Arc<dyn ApprovalAuthorityStorePort> =
                Arc::new(store.v0200_approval_authority_store(ttl).await?);
            builder = builder
                .with_sandbox_runtime_and_authority_for_test(runtime.clone(), authority)
                .await?;
        }
        let app = builder.build().await?;

        let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))).await?;
        let addr = listener.local_addr()?;
        let state = WorkbenchState::new(
            app.clone(),
            WorkbenchConfig {
                listen_address: addr,
                allowed_origins: vec![
                    ALLOWED_ORIGIN.to_owned(),
                    "http://localhost:5173".to_owned(),
                    "tauri://localhost".to_owned(),
                ],
                static_dir: None,
                max_sse_connections: 8,
            },
            TOKEN,
        );
        let app_router = router(state.clone())
            .into_make_service_with_connect_info::<SocketAddr>();
        let shutdown = state.shutdown_token();
        let server = tokio::spawn(async move {
            axum::serve(listener, app_router)
                .with_graceful_shutdown(async move {
                    shutdown.cancelled().await;
                })
                .await
        });
        let client = Client::builder().no_proxy().build()?;
        Ok(Self {
            _dir: dir,
            app,
            client,
            addr,
            state,
            server,
            store,
            workspace,
        })
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{}", self.addr, path)
    }

    async fn request(
        &self,
        method: Method,
        path: &str,
        bearer: Option<&str>,
        origin: Option<&str>,
        body: Option<&Value>,
    ) -> Result<(StatusCode, Value)> {
        let mut builder = self.client.request(method, self.url(path));
        if let Some(token) = bearer {
            builder = builder.bearer_auth(token);
        }
        if let Some(origin) = origin {
            builder = builder.header("origin", origin);
        }
        if let Some(body) = body {
            builder = builder.json(body);
        }
        let response = tokio::time::timeout(Duration::from_secs(20), builder.send())
            .await
            .context("workbench request timeout")??;
        let status = response.status();
        let bytes = tokio::time::timeout(Duration::from_secs(20), response.bytes())
            .await
            .context("workbench response timeout")??;
        let body = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes)
                .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()))
        };
        Ok((status, body))
    }

    async fn authorized(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<(StatusCode, Value)> {
        self.request(method, path, Some(TOKEN), Some(ALLOWED_ORIGIN), body)
            .await
    }

    async fn stop(self) -> Result<()> {
        self.state.shutdown_and_drain().await;
        if tokio::time::timeout(Duration::from_secs(5), self.server).await.is_err() {
            // server was moved into timeout; process teardown handles it
        }
        Ok(())
    }
}

fn local_ingress() -> TrustedIngressContext {
    TrustedIngressContext::local_loopback_control_plane(
        "127.0.0.1:50051".parse().unwrap(),
        Some("127.0.0.1:50052".parse().unwrap()),
    )
    .unwrap()
}

async fn submit_local(
    app: &ZenAgentApp,
    session_id: &str,
    prompt_text: String,
) -> Result<zen_agent_app::SubmitPromptResult> {
    app.session()
        .submit_prompt_from_ingress(
            SubmitPromptInput {
                session_id: session_id.to_owned(),
                turn_id: None,
                prompt_text,
                skill_names: Vec::new(),
            },
            local_ingress(),
        )
        .await
        .map_err(|error| anyhow::anyhow!("submit local failed: {error:#}"))
}

async fn approve_local(
    app: &ZenAgentApp,
    approval_id: String,
    scope: ApprovalScope,
) -> Result<zen_agent_app::ApprovalResponseResult> {
    app.task()
        .respond_approval_from_ingress(
            approval_id,
            "approve".to_owned(),
            "e2e approval".to_owned(),
            RespondApprovalOptions {
                requested_scope: Some(scope),
                ..RespondApprovalOptions::default()
            },
            local_ingress(),
        )
        .await
        .map_err(|error| anyhow::anyhow!("approve local failed: {error:#}"))
}

async fn connect_writer(app: &ZenAgentApp, session_id: &str) -> Result<()> {
    let waiting = submit_local(
        app,
        session_id,
        format!("tool:mcp.{SERVER_ID}.__connect {{}}"),
    )
    .await?;
    let approval_id = waiting
        .approval_request_id
        .context("connect approval request id")?;
    let approved = approve_local(app, approval_id, ApprovalScope::Once).await?;
    assert_eq!(approved.approval_state, "APPROVED");
    Ok(())
}

async fn wait_for_pending_approval(fixture: &Fixture, session_id: &str) -> Result<Value> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        let (status, body) = fixture
            .authorized(
                Method::GET,
                &format!("/api/workbench/v1/sessions/{session_id}/approvals?state=pending"),
                None,
            )
            .await?;
        assert_eq!(status, StatusCode::OK, "{body}");
        if let Some(card) = body["items"].as_array().and_then(|items| items.last()) {
            return Ok(card.clone());
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(anyhow::anyhow!("timed out waiting for pending approval"));
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
}

async fn wait_for_task_terminal(
    app: &ZenAgentApp,
    task_id: &str,
) -> Result<zen_agent_app::TaskRuntimeSnapshot> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(task) = app.task().get_task(task_id.to_owned()).await? {
            if matches!(
                task.lifecycle_state.as_str(),
                "COMPLETED" | "FAILED" | "CANCELED"
            ) {
                return Ok(task);
            }
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(anyhow::anyhow!("timed out waiting for terminal task"));
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn v0320_workbench_mcp_write_capabilities_servers_grants_and_once_approval() -> Result<()> {
    let runtime = ScriptedDockerRuntime::new();
    let fixture = Fixture::new(Some(runtime.clone())).await?;
    let app = &fixture.app;
    let checked = app
        .diagnostics()
        .check_mcp_server_for_operator(SERVER_ID)
        .await?;
    assert_eq!(checked.grant_status.as_deref(), Some("ready"));
    assert_eq!(checked.active_mutation_grant_count, 1);

    let (status, capabilities) = fixture
        .authorized(Method::GET, "/api/workbench/v1/capabilities", None)
        .await?;
    assert_eq!(status, StatusCode::OK, "{capabilities}");
    assert_eq!(capabilities["features"]["mcp_write"], true, "{capabilities}");

    let (status, servers) = fixture
        .authorized(Method::GET, "/api/workbench/v1/mcp/servers", None)
        .await?;
    assert_eq!(status, StatusCode::OK, "{servers}");
    let server = servers["items"]
        .as_array()
        .and_then(|items| items.iter().find(|item| item["server_id"] == SERVER_ID))
        .context("writer server item")?;
    assert_eq!(server["grant_status"], "ready");
    assert_eq!(server["active_mutation_grant_count"], 1);
    assert_eq!(server["mutation_scope"], "docs/out");
    assert_eq!(server["descriptor_hint_conflicts"], json!([]));
    let rendered_servers = servers.to_string();
    assert!(!rendered_servers.contains("token"));
    assert!(!rendered_servers.contains(&fixture.workspace.to_string_lossy().replace('\\', "/")));

    let (status, grants) = fixture
        .authorized(
            Method::GET,
            &format!("/api/workbench/v1/mcp/grants?server_id={SERVER_ID}"),
            None,
        )
        .await?;
    assert_eq!(status, StatusCode::OK, "{grants}");
    let items = grants["items"].as_array().context("grants items")?;
    assert_eq!(items.len(), 1, "{grants}");
    assert_eq!(items[0]["normalized_tool_name"], "mcp.writer.write_doc");
    assert_eq!(items[0]["is_active"], true);
    assert_eq!(items[0]["workspace_scope"], "docs/out");

    let (status, created) = fixture
        .authorized(
            Method::POST,
            "/api/workbench/v1/sessions",
            Some(&json!({"title": "mcp write e2e"})),
        )
        .await?;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let session_id = created["session_id"]
        .as_str()
        .context("session_id")?
        .to_owned();
    connect_writer(app, &session_id).await?;
    assert_eq!(runtime.tool_calls().len(), 0);

    let input = json!({
        "path": "docs/out/report.md",
        "content": format!("workspace docs with {SECRET_INPUT}"),
    });
    let prompt = format!("tool:mcp.{SERVER_ID}.write_doc {input}");
    let (status, accepted) = fixture
        .authorized(
            Method::POST,
            &format!("/api/workbench/v1/sessions/{session_id}/turns"),
            Some(&json!({"prompt": prompt})),
        )
        .await?;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");

    let card = wait_for_pending_approval(&fixture, &session_id).await?;
    assert_eq!(card["allowed_scopes"], json!(["once"]), "{card}");
    assert_eq!(card["server_id"], SERVER_ID, "{card}");
    assert_eq!(card["raw_tool_name"], "write_doc", "{card}");
    assert_eq!(card["mutation_scope"], "docs/out", "{card}");
    let rendered_card = card.to_string();
    assert!(!rendered_card.contains(SECRET_INPUT), "{rendered_card}");
    assert!(!rendered_card.contains(SECRET_OUTPUT), "{rendered_card}");
    assert!(!rendered_card.contains("mcp_preview"), "{rendered_card}");
    assert!(!rendered_card.contains("redacted_shape"), "{rendered_card}");
    let approval_id = card["approval_request_id"]
        .as_str()
        .context("approval_request_id")?
        .to_owned();

    let (status, detail) = fixture
        .authorized(
            Method::GET,
            &format!("/api/workbench/v1/approvals/{approval_id}"),
            None,
        )
        .await?;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(detail["server_id"], SERVER_ID);
    assert_eq!(detail["raw_tool_name"], "write_doc");
    assert_eq!(detail["mutation_scope"], "docs/out");
    assert!(!detail.to_string().contains(SECRET_INPUT));

    let (status, denied_session) = fixture
        .authorized(
            Method::POST,
            &format!("/api/workbench/v1/approvals/{approval_id}/respond"),
            Some(&json!({
                "decision": "approve",
                "approval_scope": "session",
            })),
        )
        .await?;
    assert_eq!(status, StatusCode::FORBIDDEN, "{denied_session}");
    assert_eq!(denied_session["error"], "workbench.forbidden");

    let (status, approved) = fixture
        .authorized(
            Method::POST,
            &format!("/api/workbench/v1/approvals/{approval_id}/respond"),
            Some(&json!({
                "decision": "approve",
                "approval_scope": "once",
                "note": "workbench e2e once",
            })),
        )
        .await?;
    assert_eq!(status, StatusCode::OK, "{approved}");
    assert_eq!(approved["approval_state"], "APPROVED");
    assert_eq!(approved["effective_scope"], "once");
    let task_id = approved["task_id"].as_str().context("task_id")?.to_owned();
    let task = wait_for_task_terminal(app, &task_id).await?;
    assert_eq!(task.lifecycle_state, "COMPLETED");
    assert_eq!(runtime.tool_calls(), vec!["write_doc".to_owned()]);

    let tool_calls = app.task().list_task_tool_calls(task_id).await?;
    let completed = tool_calls
        .iter()
        .find(|call| call.tool_name == "mcp.writer.write_doc")
        .context("completed write tool call")?;
    let output = completed.output_json.as_deref().unwrap_or_default();
    assert!(!output.contains(SECRET_INPUT), "{output}");
    assert!(!output.contains(SECRET_OUTPUT), "{output}");
    assert!(output.contains("untrusted_external_tool_output"), "{output}");
    let output_json: Value = serde_json::from_str(output)?;
    assert_eq!(output_json["contract_kind"], "mcp_mutation_outcome");
    assert_eq!(output_json["server_id"], SERVER_ID);
    assert_eq!(output_json["raw_tool_name"], "write_doc");
    assert_eq!(output_json["mutation_scope"], "docs/out");
    assert_eq!(output_json["approval_scope"], "once");
    assert!(output_json["rollback_hint"].is_string(), "{output}");

    let _ = &fixture.store;
    fixture.stop().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn v0320_workbench_mcp_capabilities_false_without_docker() -> Result<()> {
    let fixture = Fixture::new(None).await?;
    let (status, capabilities) = fixture
        .authorized(Method::GET, "/api/workbench/v1/capabilities", None)
        .await?;
    assert_eq!(status, StatusCode::OK, "{capabilities}");
    assert_eq!(capabilities["features"]["mcp_write"], false, "{capabilities}");
    fixture.stop().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn v0320_workbench_mcp_servers_surface_conflicts_after_connect() -> Result<()> {
    let runtime = ScriptedDockerRuntime::new().with_write_doc_read_only_hint(Some(true));
    let fixture = Fixture::new(Some(runtime)).await?;
    fixture
        .app
        .diagnostics()
        .check_mcp_server_for_operator(SERVER_ID)
        .await?;
    let started = fixture.app.session().start_session().await?;
    connect_writer(&fixture.app, &started.session_id).await?;
    let (status, servers) = fixture
        .authorized(Method::GET, "/api/workbench/v1/mcp/servers", None)
        .await?;
    assert_eq!(status, StatusCode::OK, "{servers}");
    let server = servers["items"]
        .as_array()
        .and_then(|items| items.iter().find(|item| item["server_id"] == SERVER_ID))
        .context("writer server item")?;
    assert_eq!(server["descriptor_hint_conflicts"], json!(["write_doc"]), "{servers}");
    let _ = &fixture.workspace;
    fixture.stop().await?;
    Ok(())
}
