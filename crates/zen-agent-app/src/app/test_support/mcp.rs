use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    CredentialScope, ExternalSourceId, ExternalSourceKind, ExternalSourceTrustPolicy,
    ExternalSourceTrustPolicyId, ExternalSourceTrustReadinessState, ManagedRuntimeKind,
    ManagedRuntimeReasonCode, RuntimeResolutionEvidence, RuntimeResolutionSource,
    RuntimeResolutionState, RuntimeSideEffectMode, SecretInjectionMode,
    SourceDiagnosticsVisibility, SourceTransport, ToolPermissionLevel,
};
use zen_agent_ports::{ExternalSourceTrustPolicyStorePort, McpClientPort};

use crate::{McpOperatorConfigCatalogInput, McpOperatorConfigInput, RuntimeBuilder, ZenAgentApp};

pub fn http_mcp_trust_policy_for_test(
    policy_id: &str,
    source_id: &str,
) -> Result<ExternalSourceTrustPolicy> {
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

pub fn sse_mcp_trust_policy_for_test(
    policy_id: &str,
    source_id: &str,
) -> Result<ExternalSourceTrustPolicy> {
    ExternalSourceTrustPolicy::new(
        ExternalSourceTrustPolicyId::new_for_test(policy_id)?,
        ExternalSourceKind::Mcp,
        ExternalSourceId::new(source_id)?,
        vec![CredentialScope::Mcp],
        vec![ToolPermissionLevel::Read],
        vec![SourceTransport::Sse],
        true,
        false,
        SecretInjectionMode::EnvReferenceOnly,
        SourceDiagnosticsVisibility::RedactedSummary,
        None,
        Some("redact.mcp".to_owned()),
        ExternalSourceTrustReadinessState::Trusted,
    )
}

pub fn stdio_mcp_trust_policy_for_test(
    policy_id: &str,
    source_id: &str,
) -> Result<ExternalSourceTrustPolicy> {
    ExternalSourceTrustPolicy::new(
        ExternalSourceTrustPolicyId::new_for_test(policy_id)?,
        ExternalSourceKind::Mcp,
        ExternalSourceId::new(source_id)?,
        vec![CredentialScope::Mcp],
        vec![ToolPermissionLevel::Read],
        vec![SourceTransport::Stdio],
        false,
        true,
        SecretInjectionMode::EnvReferenceOnly,
        SourceDiagnosticsVisibility::RedactedSummary,
        None,
        Some("redact.mcp".to_owned()),
        ExternalSourceTrustReadinessState::Trusted,
    )
}

pub async fn build_http_mcp_operator_service_for_test(
    workspace_root: PathBuf,
    mcp_client: Arc<dyn McpClientPort>,
    trust_policy: Option<ExternalSourceTrustPolicy>,
) -> Result<ZenAgentApp> {
    std::fs::create_dir_all(&workspace_root)?;
    let (database_path, database_url) = temp_db_path("mcp-http-operator");
    let store = SqliteRuntimeStateStore::connect_v0200_fenced(
        &database_path,
        zen_agent_domain::ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
    )
    .await?;
    if let Some(policy) = trust_policy {
        store.upsert_trust_policy(policy).await?;
    }
    RuntimeBuilder::sqlite_defaults()
        .with_database_url(database_url)
        .with_sqlite_runtime_state_store(store.clone())
        .with_workspace_root(workspace_root)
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
                credential_env_keys: vec!["ZEN_AGENT_MCP_DOCS_TOKEN".to_owned()],
                timeout_secs: 8,
                connect_timeout_secs: 2,
                request_timeout_secs: 2,
                tool_execution_timeout_secs: 30,
                max_response_bytes: 65536,
                allow_localhost: false,
                startup_policy: "manual".to_owned(),
                allowed_tool_name_prefixes: vec!["mcp.docs_http.".to_owned()],
                allowed_tool_names: vec!["search_docs_0".to_owned(), "search_docs_1".to_owned()],
                allowed_resource_uri_prefixes: vec![
                    "https://mcp.example.test/resources/".to_owned()
                ],
                read_only: true,
                operator_attest_read_only: false,
                trust_state: None,
                oauth_registration: None,
                ..Default::default()
            }],
            errors: vec![],
        })
        .with_in_memory_approved_handoffs_for_test()
        .await?
        .build()
        .await
}

pub async fn build_sse_mcp_operator_service_for_test(
    workspace_root: PathBuf,
    mcp_client: Arc<dyn McpClientPort>,
    trust_policy: Option<ExternalSourceTrustPolicy>,
) -> Result<ZenAgentApp> {
    std::fs::create_dir_all(&workspace_root)?;
    let (database_path, database_url) = temp_db_path("mcp-sse-operator");
    let store = SqliteRuntimeStateStore::connect_v0200_fenced(
        &database_path,
        zen_agent_domain::ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
    )
    .await?;
    if let Some(policy) = trust_policy {
        store.upsert_trust_policy(policy).await?;
    }
    RuntimeBuilder::sqlite_defaults()
        .with_database_url(database_url)
        .with_sqlite_runtime_state_store(store.clone())
        .with_workspace_root(workspace_root)
        .with_mcp_client(mcp_client)
        .with_mcp_operator_store(Arc::new(store.clone()))
        .with_external_source_trust_policy_store(Arc::new(store.clone()))
        .with_mcp_operator_config_catalog(McpOperatorConfigCatalogInput {
            configs: vec![McpOperatorConfigInput {
                server_id: "docs_sse".to_owned(),
                display_name: "Docs SSE".to_owned(),
                enabled: true,
                transport: "sse".to_owned(),
                command: None,
                runtime_kind: None,
                script_entrypoint: None,
                runtime_resolution: None,
                endpoint_url: Some("https://mcp.example.test/events".to_owned()),
                args: vec![],
                working_dir: None,
                env_keys: vec![],
                credential_ref: Some("credential.mcp.docs".to_owned()),
                header_ref_names: vec!["Authorization".to_owned()],
                credential_env_keys: vec!["ZEN_AGENT_MCP_DOCS_TOKEN".to_owned()],
                timeout_secs: 8,
                connect_timeout_secs: 2,
                request_timeout_secs: 2,
                tool_execution_timeout_secs: 30,
                max_response_bytes: 65536,
                allow_localhost: false,
                startup_policy: "manual".to_owned(),
                allowed_tool_name_prefixes: vec!["mcp.docs_sse.".to_owned()],
                allowed_tool_names: vec!["search_docs_0".to_owned(), "search_docs_1".to_owned()],
                allowed_resource_uri_prefixes: vec![
                    "https://mcp.example.test/resources/".to_owned()
                ],
                read_only: true,
                operator_attest_read_only: false,
                trust_state: None,
                oauth_registration: None,
                ..Default::default()
            }],
            errors: vec![],
        })
        .build()
        .await
}

pub async fn build_runtime_mcp_operator_service_for_test(
    workspace_root: PathBuf,
    mcp_client: Arc<dyn McpClientPort>,
) -> Result<ZenAgentApp> {
    std::fs::create_dir_all(&workspace_root)?;
    let (database_path, database_url) = temp_db_path("mcp-runtime-operator");
    let store = SqliteRuntimeStateStore::connect_v0200_fenced(
        &database_path,
        zen_agent_domain::ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
    )
    .await?;
    RuntimeBuilder::sqlite_defaults()
        .with_database_url(database_url)
        .with_sqlite_runtime_state_store(store.clone())
        .with_workspace_root(workspace_root)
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
                credential_env_keys: vec![],
                timeout_secs: 8,
                connect_timeout_secs: 8,
                request_timeout_secs: 8,
                tool_execution_timeout_secs: 30,
                max_response_bytes: 65536,
                allow_localhost: false,
                startup_policy: "manual".to_owned(),
                allowed_tool_name_prefixes: vec!["mcp.runtime_docs.".to_owned()],
                allowed_tool_names: vec!["search_docs_0".to_owned()],
                allowed_resource_uri_prefixes: vec!["mcp://runtime_docs/".to_owned()],
                read_only: true,
                operator_attest_read_only: false,
                trust_state: None,
                oauth_registration: None,
                ..Default::default()
            }],
            errors: vec![],
        })
        .build()
        .await
}

fn temp_db_path(prefix: &str) -> (PathBuf, String) {
    let path = std::env::temp_dir().join(format!("{prefix}-{}.sqlite3", uuid::Uuid::new_v4()));
    let url = format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"));
    (path, url)
}
