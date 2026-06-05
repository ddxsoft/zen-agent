use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use zen_agent_adapters::{SqliteRuntimeStateStore, StubChatModel};
use zen_agent_app::{
    build_sqlite_backed_app_service_with_database_url_workspace_root_and_chat_model,
    build_sqlite_backed_app_service_with_mcp_operator_for_test,
    ConfiguredSqliteSessionRuntimeAppService, McpOperatorConfigCatalogInput,
    McpOperatorConfigInput,
};
use zen_agent_domain::{
    CredentialScope, ExternalSourceId, ExternalSourceKind, ExternalSourceTrustPolicy,
    ExternalSourceTrustPolicyId, ExternalSourceTrustReadinessState, ManagedRuntimeKind,
    ManagedRuntimeReasonCode, RuntimeResolutionEvidence, RuntimeResolutionSource,
    RuntimeResolutionState, RuntimeSideEffectMode, SecretInjectionMode,
    SourceDiagnosticsVisibility, SourceTransport, ToolPermissionLevel,
};
use zen_agent_ports::{
    ExternalSourceTrustPolicyStorePort, McpClientPort, McpConnectionStatus, McpInitializeRequest,
    McpInvokeToolRequest, McpInvokeToolResult, McpListResourcesRequest, McpListToolsRequest,
    McpReadResourceRequest, McpReadResourceResult, McpResourceDescriptor, McpToolDescriptor,
};

#[tokio::test]
async fn mcp_operator_lists_toggles_and_checks_server_without_eager_startup() -> anyhow::Result<()>
{
    let service = build_sqlite_backed_app_service_with_mcp_operator_for_test(
        std::env::temp_dir().join(format!("zen-agent-mcp-operator-{}", uuid::Uuid::new_v4())),
    )
    .await?;

    let servers = service.list_mcp_servers_for_operator().await?;
    let docs = servers
        .iter()
        .find(|server| server.server_id == "docs")
        .expect("docs server");
    assert!(docs.enabled);
    assert_eq!(docs.runtime_state, "enabled");
    assert_eq!(docs.reason_code, "mcp.operator.config.ready");
    assert_eq!(docs.credential_refs, vec!["DOCS_TOKEN".to_owned()]);
    assert!(docs.latest_check.is_none());
    assert!(servers.iter().any(|server| {
        server.server_id == "broken.json" && server.reason_code == "mcp.operator.config.invalid"
    }));

    let disabled = service
        .disable_mcp_server_for_operator("docs", Some("operator maintenance".to_owned()))
        .await?;
    assert!(!disabled.enabled);
    assert_eq!(disabled.runtime_state, "disabled");
    assert_eq!(disabled.next_action.as_deref(), Some("enable"));

    let enabled = service.enable_mcp_server_for_operator("docs").await?;
    assert!(enabled.enabled);
    assert_eq!(enabled.next_action.as_deref(), Some("check"));

    let evidence = service.check_mcp_server_for_operator("docs").await?;
    assert_eq!(evidence.runtime_state, "ready");
    assert_eq!(evidence.reason_code, "mcp.operator.check.succeeded");
    assert_eq!(evidence.tool_count, 1);
    assert_eq!(evidence.resource_count, 1);
    assert_eq!(evidence.redaction_marker, "credential_refs_only");
    assert!(evidence.config_digest.starts_with("sha256:"));

    let inspected = service.inspect_mcp_server_for_operator("docs").await?;
    assert_eq!(
        inspected
            .latest_check
            .as_ref()
            .map(|check| check.evidence_id.as_str()),
        Some(evidence.evidence_id.as_str())
    );
    assert_eq!(inspected.runtime_state, "ready");

    Ok(())
}

#[tokio::test]
async fn mcp_operator_http_check_requires_trusted_network_policy_before_connecting() -> Result<()> {
    let mcp_client = CountingMcpClient::ready("docs_http");
    let service = build_sqlite_backed_app_service_with_http_mcp_operator_for_test(
        unique_workspace("mcp-http-check-missing-trust")?,
        mcp_client.clone(),
        None,
    )
    .await?;

    let evidence = service.check_mcp_server_for_operator("docs_http").await?;

    assert_eq!(evidence.runtime_state, "blocked");
    assert_eq!(evidence.reason_code, "mcp.trust.missing_policy");
    assert_eq!(evidence.transport, "http");
    assert_eq!(evidence.network_egress_posture, "denied");
    assert_eq!(mcp_client.initialize_count(), 0);
    Ok(())
}

#[tokio::test]
async fn mcp_operator_http_check_runs_when_trust_allows_transport_and_network() -> Result<()> {
    let mcp_client = CountingMcpClient::ready("docs_http");
    let service = build_sqlite_backed_app_service_with_http_mcp_operator_for_test(
        unique_workspace("mcp-http-check-trusted")?,
        mcp_client.clone(),
        Some(http_mcp_trust_policy(
            "00000000-0000-0000-0000-000000000721",
            "mcp.docs_http",
        )?),
    )
    .await?;

    let evidence = service.check_mcp_server_for_operator("docs_http").await?;

    assert_eq!(evidence.runtime_state, "ready");
    assert_eq!(evidence.reason_code, "mcp.operator.check.succeeded");
    assert_eq!(evidence.transport, "http");
    assert_eq!(evidence.network_egress_posture, "allowed");
    assert_eq!(mcp_client.initialize_count(), 1);
    Ok(())
}

#[tokio::test]
async fn mcp_operator_http_check_records_transport_evidence_without_secret_values() -> Result<()> {
    let service = build_sqlite_backed_app_service_with_http_mcp_operator_for_test(
        unique_workspace("mcp-http-check-evidence")?,
        CountingMcpClient::ready_with_catalog("docs_http", 2, 1),
        Some(http_mcp_trust_policy(
            "00000000-0000-0000-0000-000000000722",
            "mcp.docs_http",
        )?),
    )
    .await?;

    let evidence = service.check_mcp_server_for_operator("docs_http").await?;

    assert_eq!(evidence.runtime_state, "ready");
    assert_eq!(evidence.transport, "http");
    assert_eq!(
        evidence.endpoint_summary.as_deref(),
        Some("https://mcp.example.test")
    );
    assert_eq!(evidence.network_egress_posture, "allowed");
    assert_eq!(evidence.tls_policy, "required");
    assert_eq!(evidence.response_byte_bound, 65536);
    assert_eq!(
        evidence.credential_refs,
        vec![
            "credential.mcp.docs".to_owned(),
            "header:Authorization".to_owned()
        ]
    );
    let serialized = serde_json::to_string(&evidence)?;
    assert!(!serialized.contains("sk-live-secret"));
    assert!(!serialized.contains("Bearer"));

    let inspected = service.inspect_mcp_server_for_operator("docs_http").await?;
    assert_eq!(
        inspected
            .latest_check
            .as_ref()
            .map(|check| check.transport.as_str()),
        Some("http")
    );
    Ok(())
}

#[tokio::test]
async fn mcp_operator_http_check_records_transport_error_category() -> Result<()> {
    let service = build_sqlite_backed_app_service_with_http_mcp_operator_for_test(
        unique_workspace("mcp-http-check-unauthorized")?,
        CountingMcpClient::initialize_error("docs_http", "MCP HTTP unauthorized"),
        Some(http_mcp_trust_policy(
            "00000000-0000-0000-0000-000000000723",
            "mcp.docs_http",
        )?),
    )
    .await?;

    let evidence = service.check_mcp_server_for_operator("docs_http").await?;

    assert_eq!(evidence.runtime_state, "degraded");
    assert_eq!(evidence.reason_code, "mcp.operator.transport.unauthorized");
    assert_eq!(
        evidence.transport_error_category.as_deref(),
        Some("unauthorized")
    );
    Ok(())
}

#[tokio::test]
async fn runtime_declared_stdio_setup_needed_records_runtime_evidence_without_startup() -> Result<()>
{
    let mcp_client = CountingMcpClient::ready("runtime_docs");
    let service = build_sqlite_backed_app_service_with_runtime_mcp_operator_for_test(
        unique_workspace("mcp-runtime-setup-needed")?,
        mcp_client.clone(),
    )
    .await?;

    let evidence = service
        .check_mcp_server_for_operator("runtime_docs")
        .await?;

    assert_eq!(evidence.runtime_state, "blocked");
    assert_eq!(evidence.reason_code, "mcp.operator.runtime.setup_needed");
    assert_eq!(mcp_client.initialize_count(), 0);
    let runtime = evidence
        .runtime_resolution
        .as_ref()
        .expect("runtime evidence");
    assert_eq!(runtime.runtime_kind, ManagedRuntimeKind::Node);
    assert_eq!(runtime.state, RuntimeResolutionState::SetupNeeded);
    Ok(())
}

#[derive(Debug, Clone)]
struct CountingMcpClient {
    server_id: String,
    initialize_count: Arc<AtomicUsize>,
    tool_count: usize,
    resource_count: usize,
    initialize_error: Option<String>,
}

impl CountingMcpClient {
    fn ready(server_id: impl Into<String>) -> Arc<Self> {
        Self::ready_with_catalog(server_id, 1, 1)
    }

    fn ready_with_catalog(
        server_id: impl Into<String>,
        tool_count: usize,
        resource_count: usize,
    ) -> Arc<Self> {
        Arc::new(Self {
            server_id: server_id.into(),
            initialize_count: Arc::new(AtomicUsize::new(0)),
            tool_count,
            resource_count,
            initialize_error: None,
        })
    }

    fn initialize_error(server_id: impl Into<String>, message: impl Into<String>) -> Arc<Self> {
        Arc::new(Self {
            server_id: server_id.into(),
            initialize_count: Arc::new(AtomicUsize::new(0)),
            tool_count: 0,
            resource_count: 0,
            initialize_error: Some(message.into()),
        })
    }

    fn initialize_count(&self) -> usize {
        self.initialize_count.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl McpClientPort for CountingMcpClient {
    async fn initialize(&self, request: McpInitializeRequest) -> Result<McpConnectionStatus> {
        if request.server_id != self.server_id {
            return Err(anyhow!("unknown MCP server: {}", request.server_id));
        }
        self.initialize_count.fetch_add(1, Ordering::SeqCst);
        if let Some(error) = &self.initialize_error {
            return Err(anyhow!(error.clone()));
        }
        Ok(McpConnectionStatus {
            server_id: request.server_id,
            state: "ready".to_owned(),
            message: "counting MCP server initialized".to_owned(),
        })
    }

    async fn list_tools(&self, request: McpListToolsRequest) -> Result<Vec<McpToolDescriptor>> {
        if request.server_id != self.server_id {
            return Err(anyhow!("unknown MCP server: {}", request.server_id));
        }
        Ok((0..self.tool_count)
            .map(|index| McpToolDescriptor {
                name: format!("search_docs_{index}"),
                description: "Search docs".to_owned(),
                input_schema_json: "{}".to_owned(),
                read_only: true,
            })
            .collect())
    }

    async fn list_resources(
        &self,
        request: McpListResourcesRequest,
    ) -> Result<Vec<McpResourceDescriptor>> {
        if request.server_id != self.server_id {
            return Err(anyhow!("unknown MCP server: {}", request.server_id));
        }
        Ok((0..self.resource_count)
            .map(|index| McpResourceDescriptor {
                uri: format!("https://mcp.example.test/resources/readme-{index}"),
                name: "Readme".to_owned(),
                content_type: Some("text/markdown".to_owned()),
            })
            .collect())
    }

    async fn read_resource(
        &self,
        request: McpReadResourceRequest,
    ) -> Result<McpReadResourceResult> {
        Ok(McpReadResourceResult {
            content_json: "{}".to_owned(),
            original_bytes: 2,
            returned_bytes: 2,
            truncated: false,
            server_id: request.server_id,
            resource_uri: request.resource_uri,
        })
    }

    async fn invoke_tool(&self, request: McpInvokeToolRequest) -> Result<McpInvokeToolResult> {
        Ok(McpInvokeToolResult {
            output_json: "{}".to_owned(),
            original_bytes: 2,
            returned_bytes: 2,
            truncated: false,
            server_id: request.server_id,
            raw_tool_name: request.raw_tool_name,
        })
    }

    async fn connection_status(&self, server_id: &str) -> Result<McpConnectionStatus> {
        Ok(McpConnectionStatus {
            server_id: server_id.to_owned(),
            state: "not_started".to_owned(),
            message: "not initialized".to_owned(),
        })
    }

    async fn close(&self, _server_id: &str) -> Result<()> {
        Ok(())
    }
}

async fn build_sqlite_backed_app_service_with_http_mcp_operator_for_test(
    workspace_root: std::path::PathBuf,
    mcp_client: Arc<dyn McpClientPort>,
    trust_policy: Option<ExternalSourceTrustPolicy>,
) -> Result<ConfiguredSqliteSessionRuntimeAppService<StubChatModel>> {
    std::fs::create_dir_all(&workspace_root)?;
    let database_url = temp_db_url("mcp-http-operator");
    let store = SqliteRuntimeStateStore::connect(&database_url).await?;
    if let Some(policy) = trust_policy {
        store.upsert_trust_policy(policy).await?;
    }
    Ok(
        build_sqlite_backed_app_service_with_database_url_workspace_root_and_chat_model(
            &database_url,
            workspace_root,
            StubChatModel,
        )
        .await?
        .with_mcp_client(mcp_client)
        .with_mcp_operator_store(Arc::new(store.clone()))
        .with_external_source_trust_policy_store(Arc::new(store.clone()))
        .with_mcp_operator_config_catalog(McpOperatorConfigCatalogInput {
            configs: vec![McpOperatorConfigInput {
                server_id: "docs_http".to_owned(),
                display_name: "Docs HTTP".to_owned(),
                enabled: true,
                transport: "http".to_owned(),
                command: None,
                runtime_kind: None,
                script_entrypoint: None,
                runtime_resolution: None,
                endpoint_url: Some("https://mcp.example.test/rpc".to_owned()),
                args: vec![],
                working_dir: None,
                env_keys: vec![],
                credential_ref: Some("credential.mcp.docs".to_owned()),
                header_ref_names: vec!["Authorization".to_owned()],
                timeout_secs: 8,
                connect_timeout_secs: 2,
                request_timeout_secs: 2,
                max_response_bytes: 65536,
                allow_localhost: false,
                startup_policy: "manual".to_owned(),
                allowed_tool_name_prefixes: vec!["mcp.docs_http.".to_owned()],
                allowed_resource_uri_prefixes: vec![
                    "https://mcp.example.test/resources/".to_owned()
                ],
                read_only: true,
                trust_state: None,
            }],
            errors: vec![],
        }),
    )
}

async fn build_sqlite_backed_app_service_with_runtime_mcp_operator_for_test(
    workspace_root: std::path::PathBuf,
    mcp_client: Arc<dyn McpClientPort>,
) -> Result<ConfiguredSqliteSessionRuntimeAppService<StubChatModel>> {
    std::fs::create_dir_all(&workspace_root)?;
    let database_url = temp_db_url("mcp-runtime-operator");
    let store = SqliteRuntimeStateStore::connect(&database_url).await?;
    Ok(
        build_sqlite_backed_app_service_with_database_url_workspace_root_and_chat_model(
            &database_url,
            workspace_root,
            StubChatModel,
        )
        .await?
        .with_mcp_client(mcp_client)
        .with_mcp_operator_store(Arc::new(store.clone()))
        .with_mcp_operator_config_catalog(McpOperatorConfigCatalogInput {
            configs: vec![McpOperatorConfigInput {
                server_id: "runtime_docs".to_owned(),
                display_name: "Runtime Docs".to_owned(),
                enabled: true,
                transport: "stdio".to_owned(),
                command: None,
                runtime_kind: Some("node".to_owned()),
                script_entrypoint: Some("servers/docs.js".to_owned()),
                runtime_resolution: Some(RuntimeResolutionEvidence {
                    runtime_kind: ManagedRuntimeKind::Node,
                    required_version: "22.x".to_owned(),
                    resolved_version: None,
                    source: RuntimeResolutionSource::Unresolved,
                    state: RuntimeResolutionState::SetupNeeded,
                    path_label: None,
                    cache_key: None,
                    checksum_state: None,
                    download_source_label: None,
                    reason_code: ManagedRuntimeReasonCode::SetupNeeded,
                    operator_hint: Some("Run explicit managed runtime bootstrap.".to_owned()),
                    side_effects: RuntimeSideEffectMode::None,
                }),
                endpoint_url: None,
                args: vec!["--stdio".to_owned()],
                working_dir: None,
                env_keys: vec![],
                credential_ref: None,
                header_ref_names: vec![],
                timeout_secs: 8,
                connect_timeout_secs: 8,
                request_timeout_secs: 8,
                max_response_bytes: 65536,
                allow_localhost: false,
                startup_policy: "manual".to_owned(),
                allowed_tool_name_prefixes: vec!["mcp.runtime_docs.".to_owned()],
                allowed_resource_uri_prefixes: vec!["mcp://runtime_docs/".to_owned()],
                read_only: true,
                trust_state: None,
            }],
            errors: vec![],
        }),
    )
}

fn http_mcp_trust_policy(policy_id: &str, source_id: &str) -> Result<ExternalSourceTrustPolicy> {
    ExternalSourceTrustPolicy::new(
        ExternalSourceTrustPolicyId::new_for_test(policy_id)?,
        ExternalSourceKind::Mcp,
        ExternalSourceId::new(source_id)?,
        vec![CredentialScope::Mcp],
        vec![ToolPermissionLevel::Read],
        vec![SourceTransport::Http],
        true,
        false,
        SecretInjectionMode::EnvReferenceOnly,
        SourceDiagnosticsVisibility::RedactedSummary,
        None,
        Some("redact.mcp".to_owned()),
        ExternalSourceTrustReadinessState::Trusted,
    )
}

fn unique_workspace(prefix: &str) -> Result<std::path::PathBuf> {
    Ok(std::env::temp_dir().join(format!("{prefix}-{}", uuid::Uuid::new_v4())))
}

fn temp_db_url(prefix: &str) -> String {
    let path = std::env::temp_dir().join(format!("{prefix}-{}.sqlite3", uuid::Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}
