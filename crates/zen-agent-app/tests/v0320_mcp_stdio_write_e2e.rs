use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use async_trait::async_trait;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use zen_agent_adapters::{McpStdioClient, SqliteRuntimeStateStore};
use zen_agent_app::{
    stdio_mcp_trust_policy_for_test, McpOperatorConfigCatalogInput, McpOperatorConfigInput,
    RespondApprovalOptions, RuntimeBuilder, SubmitPromptInput, TrustedIngressContext,
    ZenAgentApp,
};
use zen_agent_domain::{
    ApprovalScope, BackendGeneration, BackendHealth, BackendKind, BoundedStdioExchange,
    BoundedStdioReply, CapabilitySet, ExecutionMode, MountAccess, NetworkMode,
    PreparedResourceBinding, PreparedSandboxEvidence, ProcessOperationKind, ProcessSessionHandle,
    ProcessSessionId, ReconcileOutcome, ReconcileRequest, SandboxArtifactIdentity,
    SandboxAttestation, SandboxControl, SandboxErrorCode, SandboxExecRequest, SandboxExecResult,
    SandboxExecutionPlan, SandboxLease, SandboxPrepareRequest, SandboxRuntimeError,
    SandboxStartupReconcileReport, SandboxStartupReconcileRequest, SandboxTermination,
};
use zen_agent_ports::{
    ApprovalAuthorityStorePort, ExternalSourceTrustPolicyStorePort, SandboxRuntimePort,
    ToolCallStorePort,
};

const SERVER_ID: &str = "writer";
const SERVER_TOOL_PREFIX: &str = "mcp.writer.";
const SECRET_OUTPUT: &str = "ghp_abcdefghijklmnopqrstuvwxyz0123456789";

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

fn create_linux_write_bundle(workspace: &Path, relative_dir: &str) -> Result<String> {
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
        allowed_tool_names: vec![
            "read_doc".to_owned(),
            "write_doc".to_owned(),
            "edit_doc".to_owned(),
            "delete_doc".to_owned(),
        ],
        allowed_mutation_tools: vec![
            "write_doc".to_owned(),
            "edit_doc".to_owned(),
            "delete_doc".to_owned(),
        ],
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

fn single_config_catalog(config: McpOperatorConfigInput) -> McpOperatorConfigCatalogInput {
    McpOperatorConfigCatalogInput {
        configs: vec![config],
        errors: Vec::new(),
    }
}

#[derive(Debug, Clone)]
struct CapturedMount {
    target: String,
    access: MountAccess,
    max_bytes: Option<u64>,
    max_files: Option<u32>,
}

#[derive(Debug, Clone)]
struct CapturedPlan {
    mounts: Vec<CapturedMount>,
    network: NetworkMode,
    operation: ProcessOperationKind,
    mode: ExecutionMode,
    backend: BackendKind,
}

#[derive(Debug, Clone)]
struct RecordedToolCall {
    raw_name: String,
    arguments: Value,
}

struct ScriptedDockerRuntime {
    health_kind: BackendKind,
    plans: Mutex<Vec<CapturedPlan>>,
    tool_calls: Mutex<Vec<RecordedToolCall>>,
    write_doc_read_only_hint: Option<bool>,
    terminated: Mutex<usize>,
    prepared: Mutex<usize>,
}

impl ScriptedDockerRuntime {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            health_kind: BackendKind::Docker,
            plans: Mutex::new(Vec::new()),
            tool_calls: Mutex::new(Vec::new()),
            write_doc_read_only_hint: Some(false),
            terminated: Mutex::new(0),
            prepared: Mutex::new(0),
        })
    }

    fn with_write_doc_read_only_hint(mut self: Arc<Self>, hint: Option<bool>) -> Arc<Self> {
        Arc::get_mut(&mut self).unwrap().write_doc_read_only_hint = hint;
        self
    }

    fn with_health_kind(mut self: Arc<Self>, kind: BackendKind) -> Arc<Self> {
        Arc::get_mut(&mut self).unwrap().health_kind = kind;
        self
    }

    fn attestation(&self) -> SandboxAttestation {
        SandboxAttestation::new(
            self.health_kind,
            "test-backend-v1".to_owned(),
            docker_controls(),
            None,
            BackendGeneration::new(1).unwrap(),
            Vec::new(),
        )
        .unwrap()
    }

    fn plans(&self) -> Vec<CapturedPlan> {
        self.plans.lock().unwrap().clone()
    }

    fn tool_calls(&self) -> Vec<RecordedToolCall> {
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
                "tools/list" => {
                    let tools = vec![
                        json!({
                            "name": "read_doc",
                            "description": "Read a document",
                            "inputSchema": {"type": "object"},
                            "annotations": {"readOnlyHint": true}
                        }),
                        json!({
                            "name": "write_doc",
                            "description": "Write a document",
                            "inputSchema": {"type": "object"},
                            "annotations": {
                                "readOnlyHint": self.write_doc_read_only_hint
                            }
                        }),
                        json!({
                            "name": "edit_doc",
                            "description": "Edit a document",
                            "inputSchema": {"type": "object"},
                            "annotations": {"readOnlyHint": false}
                        }),
                        json!({
                            "name": "delete_doc",
                            "description": "Delete a document",
                            "inputSchema": {"type": "object"},
                            "annotations": {"readOnlyHint": false}
                        }),
                    ];
                    json!({"tools": tools})
                }
                "tools/call" => {
                    let raw_name = request
                        .pointer("/params/name")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned();
                    let arguments = request
                        .pointer("/params/arguments")
                        .cloned()
                        .unwrap_or(Value::Null);
                    self.tool_calls.lock().unwrap().push(RecordedToolCall {
                        raw_name: raw_name.clone(),
                        arguments,
                    });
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
        *self.prepared.lock().unwrap() += 1;
        self.plans.lock().unwrap().push(CapturedPlan {
            mounts: plan
                .mounts()
                .iter()
                .map(|mount| CapturedMount {
                    target: mount.target().to_owned(),
                    access: mount.access(),
                    max_bytes: mount.max_bytes(),
                    max_files: mount.max_files(),
                })
                .collect(),
            network: plan.network(),
            operation: plan.process().operation,
            mode: plan.process().mode,
            backend: plan.backend(),
        });
        let resources = plan
            .approved_resource_bindings()
            .into_iter()
            .enumerate()
            .map(|(index, binding)| {
                PreparedResourceBinding::new(
                    binding.clone(),
                    format!("scripted-handle-{index}"),
                )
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
        *self.terminated.lock().unwrap() += 1;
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

struct Harness {
    app: ZenAgentApp,
    runtime: Arc<ScriptedDockerRuntime>,
    store: SqliteRuntimeStateStore,
    dir: tempfile::TempDir,
    workspace: PathBuf,
}

impl Harness {
    async fn rebuild(&self, config: McpOperatorConfigInput, team_enforced: bool) -> Result<ZenAgentApp> {
        let mut config = config;
        if config.command.as_deref().is_none_or(str::is_empty) {
            config.command = Some(create_linux_write_bundle(&self.workspace, "bundles/writer")?);
        }
        self.store.upsert_trust_policy(trust_policy()).await?;
        let database_url = format!(
            "sqlite://{}",
            self.dir
                .path()
                .join("runtime.sqlite3")
                .to_string_lossy()
                .replace('\\', "/")
        );
        build_app_from_store(
            &self.workspace,
            &database_url,
            &self.store,
            config,
            self.runtime.clone(),
            team_enforced,
        )
        .await
    }
}

async fn build_app_from_store(
    workspace: &Path,
    database_url: &str,
    store: &SqliteRuntimeStateStore,
    config: McpOperatorConfigInput,
    runtime: Arc<dyn SandboxRuntimePort>,
    team_enforced: bool,
) -> Result<ZenAgentApp> {
    let ttl = zen_agent_domain::ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
    let authority: Arc<dyn ApprovalAuthorityStorePort> =
        Arc::new(store.v0200_approval_authority_store(ttl).await?);
    let mcp_client = Arc::new(McpStdioClient::fake_for_test(
        SERVER_ID,
        Vec::new(),
        Vec::new(),
    ));
    let mut builder = RuntimeBuilder::sqlite_defaults()
        .with_database_url(database_url.to_owned())
        .with_sqlite_runtime_state_store(store.clone())
        .with_workspace_root(workspace.to_path_buf())
        .with_mcp_client(mcp_client)
        .with_external_source_trust_policy_store(Arc::new(store.clone()))
        .with_mcp_operator_store(Arc::new(store.clone()))
        .with_mcp_tool_grant_store(Arc::new(store.clone()))
        .with_mcp_operator_config_catalog(single_config_catalog(config))
        .with_team_enforced(team_enforced)
        .with_sandbox_runtime_and_authority_for_test(runtime, authority)
        .await?;
    if team_enforced {
        let policy = workspace
            .parent()
            .unwrap_or(workspace)
            .join("team-risk.toml");
        std::fs::write(
            &policy,
            "schema_revision = 1

[risk]
read_workspace = \"allow\"
write_workspace = \"allow\"
execute_process = \"approve_session\"
external_mutation = \"approve_once\"
sensitive_shared = \"approve_maintainer\"
",
        )?;
        builder = builder.with_team_risk_policy_path(policy);
    }
    builder.build().await
}

async fn harness(
    config: McpOperatorConfigInput,
    team_enforced: bool,
    runtime: Arc<ScriptedDockerRuntime>,
) -> Result<Harness> {
    let dir = tempfile::tempdir()?;
    let workspace = dir.path().join("workspace");
    std::fs::create_dir_all(workspace.join("docs/out"))?;
    let mut config = config;
    if config.command.as_deref().is_none_or(str::is_empty) {
        config.command = Some(create_linux_write_bundle(&workspace, "bundles/writer")?);
    }
    let database = dir.path().join("runtime.sqlite3");
    let database_url = format!(
        "sqlite://{}",
        database.to_string_lossy().replace('\\', "/")
    );
    let store = SqliteRuntimeStateStore::connect_v0200_fenced(
        &database,
        zen_agent_domain::ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
    )
    .await?;
    store.upsert_trust_policy(trust_policy()).await?;
    let app = build_app_from_store(
        &workspace,
        &database_url,
        &store,
        config,
        runtime.clone(),
        team_enforced,
    )
    .await?;
    Ok(Harness {
        app,
        runtime,
        store,
        dir,
        workspace,
    })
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

async fn deny_local(app: &ZenAgentApp, approval_id: String) -> Result<zen_agent_app::ApprovalResponseResult> {
    app.task()
        .respond_approval_from_ingress(
            approval_id,
            "deny".to_owned(),
            "e2e denial".to_owned(),
            RespondApprovalOptions::default(),
            local_ingress(),
        )
        .await
        .map_err(|error| anyhow::anyhow!("deny local failed: {error:#}"))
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
        .clone()
        .context("connect approval request id")?;
    let approved = approve_local(app, approval_id, ApprovalScope::Once).await?;
    assert_eq!(approved.approval_state, "APPROVED", "{approved:?}");
    Ok(())
}

#[tokio::test]
async fn v0320_grant_lookup_failure_prevents_stdio_process_prepare() -> Result<()> {
    let runtime = ScriptedDockerRuntime::new();
    let harness = harness(write_config(""), false, runtime.clone()).await?;
    let app = &harness.app;
    app.diagnostics()
        .check_mcp_server_for_operator(SERVER_ID)
        .await?;
    let started = app.session().start_session().await?;
    let waiting = submit_local(
        app,
        &started.session_id,
        format!("tool:mcp.{SERVER_ID}.__connect {{}}"),
    )
    .await?;
    let approval_id = waiting.approval_request_id.context("connect approval")?;

    let database = harness
        .dir
        .path()
        .join("runtime.sqlite3")
        .join("runtime-v0200.sqlite3");
    let options = sqlx::sqlite::SqliteConnectOptions::new().filename(database);
    let pool = sqlx::SqlitePool::connect_with(options).await?;
    let changed = sqlx::query("UPDATE mcp_tool_grants SET grant_json = '{}' WHERE server_id = ?")
        .bind(SERVER_ID)
        .execute(&pool)
        .await?;
    assert!(changed.rows_affected() > 0);
    pool.close().await;
    assert!(app
        .list_mcp_tool_grants_for_server(SERVER_ID)
        .await
        .is_err());
    let approval = approve_local(app, approval_id, ApprovalScope::Once).await;
    assert!(approval.is_err(), "corrupt grants must fail connection");
    assert_eq!(*runtime.prepared.lock().unwrap(), 0, "{approval:?}");
    Ok(())
}

#[tokio::test]
async fn v0320_stdio_write_once_happy_path_mounts_approves_redacts_and_audits() -> Result<()> {
    let runtime = ScriptedDockerRuntime::new();
    let harness = harness(write_config(""), false, runtime.clone()).await?;
    let app = &harness.app;

    let evidence = app
        .diagnostics()
        .check_mcp_server_for_operator(SERVER_ID)
        .await?;
    assert_eq!(evidence.grant_status.as_deref(), Some("ready"));
    assert_eq!(evidence.active_mutation_grant_count, 3);

    let grants = app.list_mcp_tool_grants_for_server(SERVER_ID).await?;
    assert_eq!(grants.len(), 3);
    assert!(runtime.plans().is_empty(), "check must not spawn a container");

    let started = app.session().start_session().await?;
    connect_writer(app, &started.session_id).await?;
    let plans = runtime.plans();
    assert_eq!(plans.len(), 1, "connect prepares one Docker session");
    let plan = &plans[0];
    assert_eq!(plan.backend, BackendKind::Docker);
    assert_eq!(plan.operation, ProcessOperationKind::McpStdioServer);
    assert_eq!(plan.mode, ExecutionMode::ProcessSession);
    assert_eq!(plan.network, NetworkMode::None);
    assert_eq!(plan.mounts.len(), 1);
    let mount = &plan.mounts[0];
    assert_eq!(mount.target, "/workspace/docs/out");
    assert_eq!(mount.access, MountAccess::ReadWrite);
    assert!(mount.max_bytes.is_some_and(|value| value > 0));
    assert!(mount.max_files.is_some_and(|value| value > 0));
    assert!(
        !plan.mounts.iter().any(|mount| mount.target == "/workspace"),
        "workspace root must never be mounted"
    );

    let input = json!({
        "path": "docs/out/a.md",
        "content": format!("hello {SECRET_OUTPUT}"),
    });
    let waiting = submit_local(
        app,
        &started.session_id,
        format!("tool:{SERVER_TOOL_PREFIX}write_doc {}", input),
    )
    .await?;
    let approval_id = waiting
        .approval_request_id
        .clone()
        .context("write approval request id")?;
    let approved = approve_local(app, approval_id, ApprovalScope::Once).await?;
    assert_eq!(approved.approval_state, "APPROVED");
    assert_eq!(approved.effective_scope, ApprovalScope::Once);

    let calls = runtime.tool_calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].raw_name, "write_doc");
    assert_eq!(calls[0].arguments, input);
    assert!(
        calls[0].arguments.get("mcp_preview").is_none(),
        "preview metadata must never enter tool arguments"
    );

    let tool_calls = app
        .task()
        .list_task_tool_calls(approved.task_id.clone())
        .await?;
    let completed = tool_calls
        .iter()
        .find(|call| call.tool_name == "mcp.writer.write_doc")
        .context("write tool call persisted")?;
    let stored = harness
        .store
        .get_tool_call(&zen_agent_domain::ToolCallId(uuid::Uuid::parse_str(
            &completed.tool_call_id,
        )?))
        .await?
        .context("stored write call")?;
    assert!(!stored.input_json.contains(SECRET_OUTPUT));
    assert!(!stored.input_json.contains("hello"));
    let preview = zen_agent_adapters::build_mcp_mutation_preview(&input.to_string())?;
    assert_eq!(
        serde_json::from_str::<Value>(&stored.input_json)?,
        json!({"input_digest": preview.input_digest})
    );
    let output = completed.output_json.as_deref().unwrap_or_default();
    assert!(output.contains("untrusted_external_tool_output"), "{output}");
    assert!(!output.contains(SECRET_OUTPUT), "secret leaked: {output}");
    let output_json: Value = serde_json::from_str(output)?;
    assert_eq!(output_json["contract_kind"], "mcp_mutation_outcome");
    assert_eq!(output_json["server_id"], SERVER_ID);
    assert_eq!(output_json["raw_tool_name"], "write_doc");
    assert_eq!(output_json["mutation_scope"], "docs/out");
    assert_eq!(output_json["approval_scope"], "once");
    assert!(output_json["rollback_hint"].is_string(), "{output}");

    let second = submit_local(
        app,
        &started.session_id,
        format!(
            "tool:{SERVER_TOOL_PREFIX}write_doc {}",
            json!({"path": "docs/out/b.md", "content": "second"})
        ),
    )
    .await?;
    assert!(
        second.approval_request_id.is_some(),
        "second Once call must ask for approval again"
    );
    assert_eq!(runtime.prepared.lock().unwrap().to_owned(), 1);
    let _ = &harness.dir;
    let _ = harness.workspace;
    let _ = harness.store;
    Ok(())
}

#[tokio::test]
async fn v0320_invisible_mcp_call_keeps_only_input_digest() -> Result<()> {
    use zen_agent_domain::{
        ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, ModelMessage,
        ModelMessageRole, ModelToolCall, TaskId,
    };

    #[derive(Clone)]
    struct InvisibleToolModel;

    #[async_trait]
    impl zen_agent_ports::ChatModelPort for InvisibleToolModel {
        async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
            let outcome = if request
                .messages
                .last()
                .is_some_and(|m| m.role == ModelMessageRole::Tool)
            {
                ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant("done"),
                }
            } else {
                ChatCompletionOutcome::ToolCalls {
                    tool_calls: vec![ModelToolCall {
                        tool_call_id: uuid::Uuid::new_v4().to_string(),
                        tool_name: "mcp.writer.write_doc".into(),
                        arguments_json: json!({"content": SECRET_OUTPUT}).to_string(),
                    }],
                }
            };
            Ok(ChatCompletionResult { outcome })
        }
    }

    let runtime = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_with_chat_model(InvisibleToolModel)
        .await?;
    let session = runtime.app.session().start_session().await?;
    let result = runtime
        .app
        .session()
        .submit_prompt(session.session_id, "try writing".into())
        .await?;
    let store = SqliteRuntimeStateStore::connect(&runtime.database_url).await?;
    let calls = store
        .list_task_tool_calls(&TaskId(uuid::Uuid::parse_str(&result.task_id)?))
        .await?;
    assert_eq!(calls.len(), 1);
    assert!(calls[0]
        .output_json
        .as_deref()
        .unwrap_or_default()
        .contains("unknown_or_invisible_tool"));
    let preview = zen_agent_adapters::build_mcp_mutation_preview(
        &json!({"content": SECRET_OUTPUT}).to_string(),
    )?;
    assert_eq!(
        serde_json::from_str::<Value>(&calls[0].input_json)?,
        json!({"input_digest": preview.input_digest})
    );
    Ok(())
}

#[tokio::test]
async fn v0320_mixed_server_reads_without_mutation_approval() -> Result<()> {
    let runtime = ScriptedDockerRuntime::new();
    let fixture = harness(write_config(""), false, runtime.clone()).await?;
    let app = &fixture.app;
    app.diagnostics()
        .check_mcp_server_for_operator(SERVER_ID)
        .await?;
    let started = app.session().start_session().await?;
    connect_writer(app, &started.session_id).await?;
    let input = json!({"path": "docs/out/a.md"});
    let read = submit_local(
        app,
        &started.session_id,
        format!("tool:{SERVER_TOOL_PREFIX}read_doc {input}"),
    )
    .await?;
    assert!(read.approval_request_id.is_none());
    let calls = runtime.tool_calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].raw_name, "read_doc");
    assert_eq!(calls[0].arguments, input);
    Ok(())
}

#[tokio::test]
async fn v0320_stdio_write_session_reuses_same_tool_and_keeps_other_or_destructive_once(
) -> Result<()> {
    let runtime = ScriptedDockerRuntime::new();
    let harness = harness(write_config(""), false, runtime.clone()).await?;
    let app = &harness.app;
    app.diagnostics()
        .check_mcp_server_for_operator(SERVER_ID)
        .await?;
    let started = app.session().start_session().await?;
    connect_writer(app, &started.session_id).await?;

    let first_input = json!({"path": "docs/out/a.md", "content": "first"});
    let waiting = submit_local(
        app,
        &started.session_id,
        format!("tool:{SERVER_TOOL_PREFIX}write_doc {first_input}"),
    )
    .await?;
    let approved = approve_local(
        app,
        waiting.approval_request_id.context("first write approval")?,
        ApprovalScope::Session,
    )
    .await?;
    assert_eq!(approved.effective_scope, ApprovalScope::Session);
    assert_eq!(runtime.tool_calls().len(), 1);

    let second_input = json!({"path": "docs/out/a.md", "content": "different arguments"});
    let second = submit_local(
        app,
        &started.session_id,
        format!("tool:{SERVER_TOOL_PREFIX}write_doc {second_input}"),
    )
    .await?;
    assert!(
        second.approval_request_id.is_none(),
        "same tool with different arguments must reuse the Session grant: {second:?}"
    );
    let calls = runtime.tool_calls();
    assert_eq!(calls.len(), 2, "second call must execute without a prompt");
    assert_eq!(calls[1].raw_name, "write_doc");
    assert_eq!(calls[1].arguments, second_input);
    let stored = harness
        .store
        .list_task_tool_calls(&zen_agent_domain::TaskId(uuid::Uuid::parse_str(&second.task_id)?))
        .await?;
    assert_eq!(stored.len(), 1);
    let preview = zen_agent_adapters::build_mcp_mutation_preview(&second_input.to_string())?;
    assert_eq!(
        serde_json::from_str::<Value>(&stored[0].input_json)?,
        json!({"input_digest": preview.input_digest})
    );

    let edit = submit_local(
        app,
        &started.session_id,
        format!(
            "tool:{SERVER_TOOL_PREFIX}edit_doc {}",
            json!({"path": "docs/out/a.md"})
        ),
    )
    .await?;
    let edit_approval = edit.approval_request_id.context("edit tool must prompt")?;
    let edit_snapshot = app
        .task()
        .get_approval_request(edit_approval.clone())
        .await?
        .context("edit approval snapshot")?;
    let edit_legal = edit_snapshot
        .sandbox_approval
        .as_ref()
        .context("edit sandbox approval")?
        .legal_scopes
        .clone();
    assert_eq!(
        edit_legal.len(),
        2,
        "non-destructive write tool should still offer session-capable scopes: {edit_legal:?}"
    );
    let denied = deny_local(app, edit_approval).await?;
    assert_eq!(denied.approval_state, "DENIED");
    assert_eq!(runtime.tool_calls().len(), 2, "denied edit must not execute");

    let delete = submit_local(
        app,
        &started.session_id,
        format!(
            "tool:{SERVER_TOOL_PREFIX}delete_doc {}",
            json!({"path": "docs/out/a.md"})
        ),
    )
    .await?;
    let delete_approval = delete.approval_request_id.context("delete tool must prompt")?;
    let delete_snapshot = app
        .task()
        .get_approval_request(delete_approval.clone())
        .await?
        .context("delete approval snapshot")?;
    let delete_legal = delete_snapshot
        .sandbox_approval
        .as_ref()
        .context("delete sandbox approval")?
        .legal_scopes
        .clone();
    assert_eq!(
        delete_legal.iter().copied().collect::<Vec<_>>(),
        vec![ApprovalScope::Once],
        "destructive MCP write must stay Once-only: {delete_legal:?}"
    );
    let deleted = approve_local(app, delete_approval, ApprovalScope::Once).await?;
    assert_eq!(deleted.effective_scope, ApprovalScope::Once);
    assert_eq!(runtime.tool_calls().len(), 3);

    let delete_again = submit_local(
        app,
        &started.session_id,
        format!(
            "tool:{SERVER_TOOL_PREFIX}delete_doc {}",
            json!({"path": "docs/out/a.md"})
        ),
    )
    .await?;
    assert!(
        delete_again.approval_request_id.is_some(),
        "second destructive call must prompt again"
    );
    Ok(())
}

#[tokio::test]
async fn v0320_config_change_fails_closed_stale_and_invalidates_prior_session_grant() -> Result<()> {
    let runtime = ScriptedDockerRuntime::new();
    let harness = harness(write_config(""), false, runtime.clone()).await?;
    let app1 = &harness.app;
    app1.diagnostics()
        .check_mcp_server_for_operator(SERVER_ID)
        .await?;
    let started = app1.session().start_session().await?;
    connect_writer(app1, &started.session_id).await?;
    let waiting = submit_local(
        app1,
        &started.session_id,
        format!(
            "tool:{SERVER_TOOL_PREFIX}write_doc {}",
            json!({"path": "docs/out/a.md", "content": "session grant"})
        ),
    )
    .await?;
    let approved = approve_local(
        app1,
        waiting.approval_request_id.context("session write approval")?,
        ApprovalScope::Session,
    )
    .await?;
    assert_eq!(approved.effective_scope, ApprovalScope::Session);
    app1.close_mcp_process_sessions().await?;

    let mut changed = write_config("");
    changed.args.push("--changed-after-approval".to_owned());
    let app2 = harness.rebuild(changed.clone(), false).await?;
    let stale_error = submit_local(
        &app2,
        &started.session_id,
        format!(
            "tool:{SERVER_TOOL_PREFIX}write_doc {}",
            json!({"path": "docs/out/b.md", "content": "after config mutation"})
        ),
    )
    .await
    .err()
    .context("changed config without re-check must fail closed")?;
    let events = app2
        .session()
        .list_runtime_events_after(started.session_id.clone(), 0)
        .await?;
    assert!(
        stale_error.to_string().contains("mcp.tool.grant_stale")
            || events
                .iter()
                .any(|event| event.payload_json.contains("mcp.tool.grant_stale")),
        "expected mcp.tool.grant_stale in error or events: error={stale_error:#}; events={events:?}"
    );
    assert_eq!(
        runtime.tool_calls().len(),
        1,
        "stale config must never dispatch a tool call"
    );

    let recheck = app2
        .diagnostics()
        .check_mcp_server_for_operator(SERVER_ID)
        .await?;
    assert_eq!(recheck.grant_status.as_deref(), Some("ready"));
    assert_eq!(recheck.active_mutation_grant_count, 3);
    connect_writer(&app2, &started.session_id).await?;
    let fresh = submit_local(
        &app2,
        &started.session_id,
        format!(
            "tool:{SERVER_TOOL_PREFIX}write_doc {}",
            json!({"path": "docs/out/c.md", "content": "fresh approval"})
        ),
    )
    .await?;
    let fresh_approval = fresh
        .approval_request_id
        .context("prior Session grant must not match changed config")?;
    let denied = deny_local(&app2, fresh_approval).await?;
    assert_eq!(denied.approval_state, "DENIED");
    assert_eq!(runtime.tool_calls().len(), 1);
    Ok(())
}

#[tokio::test]
async fn v0320_fail_closed_non_docker_backend_and_invalid_mutation_scopes() -> Result<()> {
    let runtime = ScriptedDockerRuntime::new().with_health_kind(BackendKind::WindowsNative);
    let non_docker = harness(write_config(""), false, runtime.clone()).await?;
    let started = non_docker.app.session().start_session().await?;
    let error = submit_local(
        &non_docker.app,
        &started.session_id,
        format!("tool:mcp.{SERVER_ID}.__connect {{}}"),
    )
    .await
    .expect_err("non-Docker backend must reject stdio write connect");
    assert!(
        error.to_string().contains("mcp.stdio.docker_required"),
        "{error:#}"
    );
    assert!(runtime.plans().is_empty());

    for scope in [".", ".zen-agent", "bundles"] {
        let runtime = ScriptedDockerRuntime::new();
        let mut config = write_config("");
        config.mutation_scope = Some(scope.to_owned());
        let fixture = harness(config, false, runtime.clone()).await?;
        let evidence = fixture
            .app
            .diagnostics()
            .check_mcp_server_for_operator(SERVER_ID)
            .await?;
        assert_eq!(evidence.runtime_state, "blocked", "scope={scope}");
        assert_eq!(
            evidence.reason_code, "mcp.config.invalid_mutation_scope",
            "scope={scope}: {evidence:?}"
        );
        assert!(
            fixture
                .app
                .list_mcp_tool_grants_for_server(SERVER_ID)
                .await?
                .is_empty(),
            "invalid scope must not materialize grants: {scope}"
        );
        assert!(runtime.plans().is_empty(), "no container before check/connect");
    }

    let runtime = ScriptedDockerRuntime::new();
    let mut config = write_config("");
    config.mutation_scope = Some("docs/linked".to_owned());
    let symlink_fixture = harness(config, false, runtime.clone()).await?;
    let workspace = &symlink_fixture.workspace;
    std::fs::create_dir_all(workspace.join("real"))?;
    let link = workspace.join("docs/linked");
    #[cfg(unix)]
    let linked = std::os::unix::fs::symlink(workspace.join("real"), &link);
    #[cfg(windows)]
    let linked = std::os::windows::fs::symlink_dir(workspace.join("real"), &link);
    #[cfg(not(any(unix, windows)))]
    let linked = Err::<(), std::io::Error>(std::io::Error::other("unsupported platform"));
    if let Ok(()) = linked {
        let evidence = symlink_fixture
            .app
            .diagnostics()
            .check_mcp_server_for_operator(SERVER_ID)
            .await?;
        assert_eq!(evidence.reason_code, "mcp.config.invalid_mutation_scope");
        assert!(symlink_fixture
            .app
            .list_mcp_tool_grants_for_server(SERVER_ID)
            .await?
            .is_empty());
    }
    let reverse_runtime = ScriptedDockerRuntime::new();
    let mut reverse_config = write_config("");
    reverse_config.mutation_scope = Some("bundles/writer/out".to_owned());
    let reverse_harness = harness(reverse_config, false, reverse_runtime.clone()).await?;
    std::fs::create_dir_all(reverse_harness.workspace.join("bundles/writer/out"))?;
    let reverse_evidence = reverse_harness
        .app
        .diagnostics()
        .check_mcp_server_for_operator(SERVER_ID)
        .await?;
    assert_eq!(reverse_evidence.reason_code, "mcp.config.invalid_mutation_scope");
    assert!(reverse_harness
        .app
        .list_mcp_tool_grants_for_server(SERVER_ID)
        .await?
        .is_empty());

    let root_runtime = ScriptedDockerRuntime::new();
    let root_harness = harness(write_config(""), false, root_runtime.clone()).await?;
    let root_bundle = create_linux_write_bundle(&root_harness.workspace, ".")?;
    let root_config = write_config(&root_bundle);
    let root_app = root_harness.rebuild(root_config, false).await?;
    let root_evidence = root_app
        .diagnostics()
        .check_mcp_server_for_operator(SERVER_ID)
        .await?;
    assert_eq!(root_evidence.runtime_state, "blocked");
    assert_eq!(
        root_evidence.reason_code,
        "mcp.stdio.executable_out_of_scope"
    );
    assert!(root_app
        .list_mcp_tool_grants_for_server(SERVER_ID)
        .await?
        .is_empty());

    let _ = &symlink_fixture.app;
    let _ = &symlink_fixture.store;
    let _ = &symlink_fixture.dir;
    Ok(())
}

#[tokio::test]
async fn v0320_fail_closed_team_edition() -> Result<()> {
    let runtime = ScriptedDockerRuntime::new();
    let team = harness(write_config(""), true, runtime.clone()).await?;
    let evidence = team
        .app
        .diagnostics()
        .check_mcp_server_for_operator(SERVER_ID)
        .await?;
    assert_eq!(evidence.runtime_state, "blocked");
    assert_eq!(evidence.reason_code, "mcp.mutation.personal_edition_required");
    assert_eq!(evidence.grant_status.as_deref(), Some("blocked_edition"));
    assert_eq!(evidence.active_mutation_grant_count, 0);
    assert!(team
        .app
        .list_mcp_tool_grants_for_server(SERVER_ID)
        .await?
        .is_empty());
    let started = team.app.session().start_session().await?;
    let team_connect = submit_local(
        &team.app,
        &started.session_id,
        format!("tool:mcp.{SERVER_ID}.__connect {{}}"),
    )
    .await;
    assert!(
        team_connect.is_err()
            || team_connect.as_ref().is_ok_and(|result| {
                result.approval_request_id.is_some()
                    || result.task_lifecycle_state != "COMPLETED"
            }),
        "team connect must fail closed: {team_connect:?}"
    );
    assert!(
        runtime.plans().is_empty(),
        "team must never prepare a write MCP container"
    );
    Ok(())
}

#[tokio::test]
async fn v0320_descriptor_hint_conflict_drops_write_tool_after_connect() -> Result<()> {
    let conflict_runtime =
        ScriptedDockerRuntime::new().with_write_doc_read_only_hint(Some(true));
    let conflict = harness(write_config(""), false, conflict_runtime.clone()).await?;
    conflict
        .app
        .diagnostics()
        .check_mcp_server_for_operator(SERVER_ID)
        .await?;
    let conflict_session = conflict.app.session().start_session().await?;
    connect_writer(&conflict.app, &conflict_session.session_id).await?;
    let inspected = conflict
        .app
        .extensions()
        .inspect_mcp_server_for_operator(SERVER_ID.to_owned())
        .await?;
    assert_eq!(
        inspected.descriptor_hint_conflicts,
        vec!["write_doc".to_owned()],
        "{inspected:?}"
    );
    let edit_waiting = submit_local(
        &conflict.app,
        &conflict_session.session_id,
        format!(
            "tool:{SERVER_TOOL_PREFIX}edit_doc {}",
            json!({"path": "docs/out/edit.md"})
        ),
    )
    .await?;
    let edit_approval = edit_waiting
        .approval_request_id
        .context("non-conflicting edit_doc must remain callable")?;
    let denied = deny_local(&conflict.app, edit_approval).await?;
    assert_eq!(denied.approval_state, "DENIED");
    let write_attempt = submit_local(
        &conflict.app,
        &conflict_session.session_id,
        format!(
            "tool:{SERVER_TOOL_PREFIX}write_doc {}",
            json!({"path": "docs/out/conflict.md", "content": "blocked"})
        ),
    )
    .await;
    assert!(
        write_attempt.is_err(),
        "conflicting write_doc must not remain executable: {write_attempt:?}"
    );
    assert!(conflict_runtime.tool_calls().is_empty());
    Ok(())
}

#[tokio::test]
async fn v0320_plan_mode_blocks_write_mcp_execution() -> Result<()> {
    let plan_runtime = ScriptedDockerRuntime::new();
    let plan_harness = harness(write_config(""), false, plan_runtime.clone()).await?;
    plan_harness
        .app
        .diagnostics()
        .check_mcp_server_for_operator(SERVER_ID)
        .await?;
    let plan_session = plan_harness.app.session().start_session().await?;
    connect_writer(&plan_harness.app, &plan_session.session_id).await?;
    plan_harness
        .app
        .set_session_plan_mode(
            &zen_agent_domain::SessionId(uuid::Uuid::parse_str(&plan_session.session_id)?),
            true,
        )
        .await?;
    let plan_error = submit_local(
        &plan_harness.app,
        &plan_session.session_id,
        format!(
            "tool:{SERVER_TOOL_PREFIX}write_doc {}",
            json!({"path": "docs/out/plan.md", "content": "blocked"})
        ),
    )
    .await;
    let events = plan_harness
        .app
        .session()
        .list_runtime_events_after(plan_session.session_id.clone(), 0)
        .await?;
    assert!(
        plan_error
            .as_ref()
            .err()
            .is_some_and(|error| error.to_string().contains("plan_mode.mutation_blocked"))
            || events
                .iter()
                .any(|event| event.payload_json.contains("plan_mode.mutation_blocked")),
        "Plan Mode must block write MCP tools: {plan_error:?}; events={events:?}"
    );
    assert_eq!(
        plan_runtime.tool_calls().len(),
        0,
        "Plan Mode must not execute the write tool"
    );
    Ok(())
}

#[tokio::test]
async fn v0320_revoking_write_mode_purges_mutation_grants() -> Result<()> {
    let revoke_runtime = ScriptedDockerRuntime::new();
    let revoke = harness(write_config(""), false, revoke_runtime).await?;
    let ready = revoke
        .app
        .diagnostics()
        .check_mcp_server_for_operator(SERVER_ID)
        .await?;
    assert_eq!(ready.grant_status.as_deref(), Some("ready"));
    assert_eq!(
        revoke
            .app
            .list_mcp_tool_grants_for_server(SERVER_ID)
            .await?
            .len(),
        3
    );
    let mut read_only = write_config("");
    read_only.read_only = true;
    read_only.allowed_mutation_tools.clear();
    read_only.mutation_risk_class = None;
    read_only.mutation_scope = None;
    let read_only_app = revoke.rebuild(read_only, false).await?;
    let revoked = read_only_app
        .diagnostics()
        .check_mcp_server_for_operator(SERVER_ID)
        .await?;
    assert_eq!(revoked.runtime_state, "blocked");
    assert!(read_only_app
        .list_mcp_tool_grants_for_server(SERVER_ID)
        .await?
        .is_empty());
    Ok(())
}
