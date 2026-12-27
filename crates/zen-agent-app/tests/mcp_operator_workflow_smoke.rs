use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use ed25519_dalek::{Signer, SigningKey};
use serde_json::json;
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use zen_agent_adapters::{FakeMcpToolOutput, McpStdioClient, SqliteRuntimeStateStore};
use zen_agent_app::{
    http_mcp_trust_policy_for_test, sse_mcp_trust_policy_for_test, stdio_mcp_trust_policy_for_test,
    McpOperatorConfigCatalogInput, McpOperatorConfigInput, RuntimeBuilder, RuntimeTestBuilder,
};
use zen_agent_domain::{
    ExternalSourceTrustPolicy, ManagedRuntimeKind, McpAuthorizationState, McpOAuthAuthorizationRecord,
    McpOAuthDeviceAuthorizationJob, McpOAuthDeviceAuthorizationJobId,
    McpOAuthDeviceAuthorizationJobState, McpOAuthMetadata, McpOAuthMetadataInput,
    McpOAuthPkceAuthorizationJob, McpOAuthPkceAuthorizationJobId,
    McpOAuthPkceAuthorizationJobState, McpOAuthTokenBinding, McpOAuthTokenMaterial, McpServerId,
    McpToolGrant, McpToolRiskClass, McpTransport, RuntimeResolutionState, WorkspaceId,
};

#[tokio::test]
async fn mcp_registry_approve_creates_immutable_draft_without_enabling_config() -> Result<()> {
    let service = RuntimeTestBuilder::sqlite().build_app().await?;
    let candidate_id = discover_mcp_registry_candidate(&service, b"mcp-github-binary-v1").await?;

    let approved = service
        .extensions()
        .approve_mcp_registry_candidate(zen_agent_app::McpRegistryApproveRequest {
            candidate_id,
            transport: McpTransport::Stdio,
            endpoint_or_command: "mcp-github".to_owned(),
            args: vec!["--read-only".to_owned()],
            allowed_tool_names: vec!["mcp.github.search".to_owned()],
            trust_policy_digest: format!("sha256:{}", "a".repeat(64)),
            artifact_reference: "oci://registry.example/mcp-github@sha256:immutable".to_owned(),
            oauth_registration_id: None,
            expires_at: None,
        })
        .await?;

    assert_eq!(approved.state, "approved_not_applied");
    assert!(approved.draft_digest.starts_with("sha256:"));
    assert_eq!(approved.next_action, "apply");
    assert!(!service
        .list_visible_tools_for_model()
        .await?
        .iter()
        .any(|tool| tool.name.starts_with("mcp.")));
    Ok(())
}

#[tokio::test]
async fn mcp_registry_approve_without_apply_cannot_check_or_execute_tool() -> Result<()> {
    let service = RuntimeTestBuilder::sqlite().build_app().await?;
    let candidate_id = discover_mcp_registry_candidate(&service, b"mcp-github-binary-v1").await?;

    service
        .extensions()
        .approve_mcp_registry_candidate(mcp_registry_approval_request(candidate_id))
        .await?;

    let check_error = service
        .diagnostics()
        .check_mcp_server_for_operator("github")
        .await
        .expect_err("approved registry draft must not create a checkable server");
    assert!(check_error
        .to_string()
        .contains("unknown MCP server: github"));
    assert!(!service
        .list_visible_tools_for_model()
        .await?
        .iter()
        .any(|tool| tool.name == "mcp.github.search"));

    let session = service.session().start_session().await?;
    let execution_error = service
        .session()
        .submit_prompt(
            session.session_id,
            "tool:mcp.github.search {\"query\":\"raw-sensitive-input\"}".to_owned(),
        )
        .await
        .expect_err("approved registry draft must not expose executable tool");
    assert!(
        execution_error
            .to_string()
            .contains("policy rejected tool: mcp.github.search"),
        "{execution_error}"
    );
    Ok(())
}

#[tokio::test]
async fn mcp_registry_revoke_approval_prevents_apply() -> Result<()> {
    let service = RuntimeTestBuilder::sqlite().build_app().await?;
    let candidate_id = discover_mcp_registry_candidate(&service, b"mcp-github-binary-v1").await?;
    let approved = service
        .extensions()
        .approve_mcp_registry_candidate(mcp_registry_approval_request(candidate_id.clone()))
        .await?;

    let revoked = service
        .extensions()
        .revoke_mcp_registry_candidate(candidate_id)
        .await?;
    assert_eq!(revoked.state, "revoked");
    assert_eq!(revoked.next_action, "rediscover");
    assert!(service
        .extensions()
        .inspect_mcp_registry_draft(revoked.candidate_id, approved.draft_digest)
        .await?
        .is_none());
    Ok(())
}

#[tokio::test]
async fn mcp_registry_rediscovery_marks_changed_candidate_stale() -> Result<()> {
    let service = RuntimeTestBuilder::sqlite().build_app().await?;
    let original_id = discover_mcp_registry_candidate(&service, b"mcp-github-binary-v1").await?;
    service
        .extensions()
        .approve_mcp_registry_candidate(mcp_registry_approval_request(original_id.clone()))
        .await?;

    let changed_id = discover_mcp_registry_candidate(&service, b"mcp-github-binary-v2").await?;
    let original = service
        .extensions()
        .inspect_mcp_registry_candidate(original_id)
        .await?;

    assert_ne!(changed_id, original.candidate_id);
    assert_eq!(original.state, "stale");
    assert_eq!(original.next_action, "rediscover");
    Ok(())
}

#[tokio::test]
async fn mcp_registry_apply_requires_matching_draft_and_config_revision() -> Result<()> {
    let service = RuntimeTestBuilder::sqlite().build_app().await?;
    let candidate_id = discover_mcp_registry_candidate(&service, b"mcp-github-binary-v1").await?;
    let approved = service
        .extensions()
        .approve_mcp_registry_candidate(mcp_registry_approval_request(candidate_id.clone()))
        .await?;

    let applied = service
        .extensions()
        .apply_mcp_registry_draft(zen_agent_app::McpRegistryApplyRequest {
            workspace_id: "default".to_owned(),
            candidate_id: candidate_id.clone(),
            draft_digest: approved.draft_digest.clone(),
            expected_config_revision: None,
        })
        .await?;
    assert_eq!(applied.state, "applied_pending_check");
    assert_eq!(applied.next_action, "mcp check");
    assert!(!service
        .list_visible_tools_for_model()
        .await?
        .iter()
        .any(|tool| tool.name.starts_with("mcp.")));

    let conflict = service
        .extensions()
        .apply_mcp_registry_draft(zen_agent_app::McpRegistryApplyRequest {
            workspace_id: "default".to_owned(),
            candidate_id,
            draft_digest: approved.draft_digest,
            expected_config_revision: None,
        })
        .await?;
    assert_eq!(
        conflict.reason_code,
        "mcp.registry.config_revision_conflict"
    );
    Ok(())
}

#[tokio::test]
async fn mcp_registry_e2e_approved_pinned_stdio_candidate_waits_for_contextful_session(
) -> Result<()> {
    let client: Arc<dyn McpClientPort> = Arc::new(McpStdioClient::fake_for_test_with_runtime(
        "github",
        vec![pilot_tool("search")],
        Vec::new(),
        Vec::new(),
        vec![pilot_output("search")],
    ));
    let service = RuntimeTestBuilder::sqlite()
        .with_workspace_root(unique_workspace("mcp-registry-reload")?)
        .build_mcp_operator_with_config(
            client,
            McpOperatorConfigCatalogInput::default(),
            vec![stdio_mcp_trust_policy_for_test(
                "00000000-0000-0000-0000-000000000745",
                "mcp.github",
            )?],
        )
        .await?;
    let candidate_id = discover_mcp_registry_candidate(&service, b"mcp-github-binary-v1").await?;
    let inspected = service
        .extensions()
        .inspect_mcp_registry_candidate(candidate_id.clone())
        .await?;
    assert_eq!(inspected.state, "discovered");
    assert_eq!(inspected.next_action, "approve");
    let inspected_json = serde_json::to_string(&inspected)?;
    for forbidden in ["mcp-github-binary-v1", "canonical_payload", "signature"] {
        assert!(!inspected_json.contains(forbidden));
    }
    let approved = service
        .extensions()
        .approve_mcp_registry_candidate(mcp_registry_approval_request(candidate_id.clone()))
        .await?;
    assert_eq!(approved.state, "approved_not_applied");
    assert!(approved.draft_digest.starts_with("sha256:"));
    let applied = service
        .extensions()
        .apply_mcp_registry_draft(zen_agent_app::McpRegistryApplyRequest {
            workspace_id: "default".to_owned(),
            candidate_id,
            draft_digest: approved.draft_digest,
            expected_config_revision: None,
        })
        .await?;
    assert_eq!(applied.state, "applied_pending_check");
    assert!(service
        .list_visible_tools_for_model()
        .await?
        .iter()
        .all(|tool| !tool.name.starts_with("mcp.github.")));
    let check = service
        .diagnostics()
        .check_mcp_server_for_operator("github")
        .await?;
    assert_eq!(check.runtime_state, "blocked");
    assert_eq!(check.reason_code, "mcp.stdio_session_context_required");
    assert_eq!(check.tool_count, 0);
    assert_eq!(check.resource_count, 0);
    assert_eq!(
        service
            .extensions()
            .current_mcp_catalog_snapshot_for_operator("github".to_owned())
            .await
            .unwrap_err()
            .to_string(),
        "mcp.stdio_session_context_required"
    );
    let visible = service.list_visible_tools_for_model().await?;
    assert!(visible
        .iter()
        .all(|tool| !tool.name.starts_with("mcp.github.")));
    Ok(())
}

#[tokio::test]
async fn mcp_registry_e2e_stale_or_revoked_candidate_cannot_reenter_active_path() -> Result<()> {
    let stale_service = RuntimeTestBuilder::sqlite().build_app().await?;
    let stale_candidate =
        discover_mcp_registry_candidate(&stale_service, b"mcp-github-binary-v1").await?;
    stale_service
        .extensions()
        .approve_mcp_registry_candidate(mcp_registry_approval_request(stale_candidate.clone()))
        .await?;
    let replacement =
        discover_mcp_registry_candidate(&stale_service, b"mcp-github-binary-v2").await?;
    assert_ne!(replacement, stale_candidate);
    let stale = stale_service
        .extensions()
        .inspect_mcp_registry_candidate(stale_candidate)
        .await?;
    assert_eq!(stale.state, "stale");
    assert_eq!(stale.next_action, "rediscover");

    let revoked_service = RuntimeTestBuilder::sqlite().build_app().await?;
    let revoked_candidate =
        discover_mcp_registry_candidate(&revoked_service, b"mcp-github-binary-v1").await?;
    let approved = revoked_service
        .extensions()
        .approve_mcp_registry_candidate(mcp_registry_approval_request(revoked_candidate.clone()))
        .await?;
    let revoked = revoked_service
        .extensions()
        .revoke_mcp_registry_candidate(revoked_candidate.clone())
        .await?;
    assert_eq!(revoked.state, "revoked");
    assert_eq!(revoked.next_action, "rediscover");
    assert!(revoked_service
        .extensions()
        .inspect_mcp_registry_draft(revoked_candidate.clone(), approved.draft_digest.clone())
        .await?
        .is_none());
    let apply = revoked_service
        .extensions()
        .apply_mcp_registry_draft(zen_agent_app::McpRegistryApplyRequest {
            workspace_id: "default".to_owned(),
            candidate_id: revoked_candidate,
            draft_digest: approved.draft_digest,
            expected_config_revision: None,
        })
        .await?;
    assert_eq!(apply.state, "not_applied");
    Ok(())
}

fn mcp_registry_approval_request(candidate_id: String) -> zen_agent_app::McpRegistryApproveRequest {
    zen_agent_app::McpRegistryApproveRequest {
        candidate_id,
        transport: McpTransport::Stdio,
        endpoint_or_command: "mcp-github".to_owned(),
        args: vec!["--read-only".to_owned()],
        allowed_tool_names: vec!["mcp.github.search".to_owned()],
        trust_policy_digest: format!("sha256:{}", "a".repeat(64)),
        artifact_reference: "oci://registry.example/mcp-github@sha256:immutable".to_owned(),
        oauth_registration_id: None,
        expires_at: None,
    }
}

async fn discover_mcp_registry_candidate(
    service: &zen_agent_app::ZenAgentApp,
    artifact: &[u8],
) -> Result<String> {
    let discovered = service
        .extensions()
        .discover_mcp_registry(zen_agent_app::McpRegistryDiscoverRequest {
            allowlist: zen_agent_adapters::McpRegistryIndexAllowlist::new(
                "mcp-registry",
                "https://registry.example/mcp/index.json",
                "root-primary",
                SigningKey::from_bytes(&[7_u8; 32])
                    .verifying_key()
                    .as_bytes()
                    .to_vec(),
                [(
                    "publisher-primary".to_owned(),
                    SigningKey::from_bytes(&[9_u8; 32])
                        .verifying_key()
                        .as_bytes()
                        .to_vec(),
                )]
                .into_iter()
                .collect(),
            ),
            index_url: "https://registry.example/mcp/index.json".to_owned(),
            index_bytes: signed_mcp_registry_index(artifact),
        })
        .await?;
    Ok(discovered.candidates[0].candidate_id.clone())
}

fn signed_mcp_registry_index(artifact: &[u8]) -> Vec<u8> {
    let manifest = br#"{\"command\":\"mcp-github\"}"#;
    let digest = |bytes: &[u8]| {
        use sha2::{Digest, Sha256};
        format!("sha256:{:x}", Sha256::digest(bytes))
    };
    let payload = json!({"registry_id":"mcp-registry","publisher_keys":[{"key_id":"publisher-primary","public_key":BASE64.encode(SigningKey::from_bytes(&[9_u8;32]).verifying_key().as_bytes())}],"entries":[{"server_package_id":"github","version":"1.0.0","publisher_key_id":"publisher-primary","manifest":BASE64.encode(manifest),"manifest_digest":digest(manifest),"transport":"stdio","artifact_reference":"mcp-github-v1","artifact":BASE64.encode(artifact),"artifact_digest":digest(artifact)}]});
    let canonical = serde_json::to_vec(&payload).expect("payload");
    let signature = SigningKey::from_bytes(&[7_u8; 32]).sign(&canonical);
    serde_json::to_vec(&json!({"registry_id":"mcp-registry","root_key_id":"root-primary","canonical_payload":BASE64.encode(canonical),"signature":BASE64.encode(signature.to_bytes())})).expect("envelope")
}
use zen_agent_ports::{
    ExternalSourceTrustPolicyStorePort, McpAuthorizationStorePort, McpClientPort,
    McpConnectionStatus, McpInitializeRequest, McpInvokeToolRequest, McpInvokeToolResult,
    McpListResourcesRequest, McpListToolsRequest, McpOAuthAccessToken,
    McpOAuthAuthorizationWorkflowPort, McpOAuthDeviceAuthorizationStart,
    McpOAuthDeviceAuthorizationStartRequest, McpOAuthDeviceAuthorizationStorePort,
    McpOAuthDevicePollOutcome, McpOAuthDevicePollRequest, McpOAuthMetadataDiscoveryRequest,
    McpOAuthMetadataQuery, McpOAuthMetadataRecord, McpOAuthPkceAuthorizationStorePort,
    McpOAuthPkceAuthorizationUrlRequest, McpOAuthPkceAuthorizationUrlStart, McpOAuthPkceCallback,
    McpOAuthPkceCallbackListenerFactoryPort, McpOAuthPkceCallbackSessionPort,
    McpOAuthPkceTokenExchangeOutcome, McpOAuthPkceTokenExchangeRequest, McpOAuthRefreshOutcome,
    McpOAuthRefreshRequest, McpOAuthRefreshToken, McpOAuthRevokeOutcome, McpOAuthRevokeRequest,
    McpOAuthTokenStorePort, McpReadResourceRequest, McpReadResourceResult, McpResourceDescriptor,
    McpToolDescriptor, McpToolGrantStorePort,
};

#[tokio::test]
async fn mcp_operator_lists_toggles_and_blocks_context_free_stdio_startup() -> anyhow::Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(
            std::env::temp_dir().join(format!("zen-agent-mcp-operator-{}", uuid::Uuid::new_v4())),
        )
        .build_mcp_operator()
        .await?;

    let servers = service.extensions().list_mcp_servers_for_operator().await?;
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
        .extensions()
        .disable_mcp_server_for_operator("docs".to_owned(), Some("operator maintenance".to_owned()))
        .await?;
    assert!(!disabled.enabled);
    assert_eq!(disabled.runtime_state, "disabled");
    assert_eq!(disabled.next_action.as_deref(), Some("enable"));

    let enabled = service
        .extensions()
        .enable_mcp_server_for_operator("docs".to_owned())
        .await?;
    assert!(enabled.enabled);
    assert_eq!(enabled.next_action.as_deref(), Some("check"));

    let evidence = service
        .diagnostics()
        .check_mcp_server_for_operator("docs")
        .await?;
    assert_eq!(evidence.runtime_state, "blocked");
    assert_eq!(evidence.reason_code, "mcp.stdio_session_context_required");
    assert_eq!(evidence.tool_count, 0);
    assert_eq!(evidence.resource_count, 0);
    assert_eq!(evidence.redaction_marker, "credential_refs_only");
    assert!(evidence.config_digest.starts_with("sha256:"));

    let inspected = service
        .extensions()
        .inspect_mcp_server_for_operator("docs".to_owned())
        .await?;
    assert_eq!(
        inspected
            .latest_check
            .as_ref()
            .map(|check| check.evidence_id.as_str()),
        Some(evidence.evidence_id.as_str())
    );
    assert_eq!(inspected.runtime_state, "blocked");
    assert_eq!(inspected.reason_code, "mcp.stdio_session_context_required");

    Ok(())
}

#[tokio::test]
async fn tavily_and_brave_stdio_pilots_remain_hidden_without_contextful_sessions() -> Result<()> {
    let client = CountingMcpClient::ready("tavily");

    let (service, trust_store) = RuntimeTestBuilder::sqlite()
        .with_workspace_root(unique_workspace("mcp-tavily-brave-pilot")?)
        .build_mcp_operator_with_config_and_store(
            client.clone(),
            McpOperatorConfigCatalogInput {
                configs: vec![
                    pilot_config("tavily", "tavily-search"),
                    pilot_config("brave_search", "brave_web_search"),
                ],
                errors: vec![],
            },
            vec![
                stdio_mcp_trust_policy_for_test(
                    "00000000-0000-0000-0000-000000000731",
                    "mcp.tavily",
                )?,
                stdio_mcp_trust_policy_for_test(
                    "00000000-0000-0000-0000-000000000732",
                    "mcp.brave_search",
                )?,
            ],
        )
        .await?;

    for server_id in ["tavily", "brave_search"] {
        let evidence = service
            .diagnostics()
            .check_mcp_server_for_operator(server_id)
            .await?;
        assert_eq!(evidence.runtime_state, "blocked");
        assert_eq!(evidence.reason_code, "mcp.stdio_session_context_required");
    }

    let visible = service.list_visible_tools_for_model().await?;
    assert!(visible.iter().all(|tool| {
        tool.name != "mcp.tavily.tavily-search" && tool.name != "mcp.brave_search.brave_web_search"
    }));
    assert_eq!(client.initialize_count(), 0);

    trust_store
        .upsert_trust_policy(stdio_mcp_trust_policy_for_test(
            "00000000-0000-0000-0000-000000000733",
            "mcp.tavily",
        )?)
        .await?;
    assert!(service
        .list_visible_tools_for_model()
        .await?
        .iter()
        .all(|tool| tool.name != "mcp.tavily.tavily-search"));
    Ok(())
}

#[tokio::test]
async fn mcp_operator_http_check_requires_trusted_network_policy_before_connecting() -> Result<()> {
    let mcp_client = CountingMcpClient::ready("docs_http");
    let service = RuntimeTestBuilder::sqlite()
        .with_workspace_root(unique_workspace("mcp-http-check-missing-trust")?)
        .build_http_mcp_operator(mcp_client.clone(), None)
        .await?;

    let evidence = service
        .diagnostics()
        .check_mcp_server_for_operator("docs_http")
        .await?;

    assert_eq!(evidence.runtime_state, "blocked");
    assert_eq!(evidence.reason_code, "mcp.trust.missing_policy");
    assert_eq!(evidence.transport, "http");
    assert_eq!(evidence.network_egress_posture, "denied");
    assert_eq!(mcp_client.initialize_count(), 0);
    let inspected = service
        .extensions()
        .inspect_mcp_server_for_operator("docs_http".to_owned())
        .await?;
    assert_eq!(inspected.reason_code, "mcp.trust.missing_policy");
    assert_eq!(
        inspected.next_action.as_deref(),
        Some("external-source-trust upsert --source-kind mcp --source-id mcp.docs_http --transport http --allow-network-egress")
    );
    Ok(())
}

#[tokio::test]
async fn mcp_operator_http_check_runs_when_trust_allows_transport_and_network() -> Result<()> {
    let mcp_client = CountingMcpClient::ready("docs_http");
    let service = RuntimeTestBuilder::sqlite()
        .with_workspace_root(unique_workspace("mcp-http-check-trusted")?)
        .build_http_mcp_operator(
            mcp_client.clone(),
            Some(http_mcp_trust_policy_for_test(
                "00000000-0000-0000-0000-000000000721",
                "mcp.docs_http",
            )?),
        )
        .await?;

    let evidence = service
        .diagnostics()
        .check_mcp_server_for_operator("docs_http")
        .await?;

    assert_eq!(evidence.runtime_state, "ready");
    assert_eq!(evidence.reason_code, "mcp.operator.check.succeeded");
    assert_eq!(evidence.transport, "http");
    assert_eq!(evidence.network_egress_posture, "allowed");
    assert_eq!(mcp_client.initialize_count(), 1);
    Ok(())
}

#[tokio::test]
async fn mcp_sse_check_refreshes_catalog_only_after_trust_and_auth() -> Result<()> {
    let blocked_client = CountingMcpClient::ready("docs_sse");
    let blocked = RuntimeTestBuilder::sqlite()
        .with_workspace_root(unique_workspace("mcp-sse-check-missing-trust")?)
        .build_sse_mcp_operator(blocked_client.clone(), None)
        .await?;

    let blocked_evidence = blocked
        .diagnostics()
        .check_mcp_server_for_operator("docs_sse")
        .await?;

    assert_eq!(blocked_evidence.runtime_state, "blocked");
    assert_eq!(blocked_evidence.reason_code, "mcp.trust.missing_policy");
    assert_eq!(blocked_evidence.transport, "sse");
    assert_eq!(blocked_evidence.network_egress_posture, "denied");
    assert_eq!(blocked_client.initialize_count(), 0);
    assert!(blocked
        .extensions()
        .current_mcp_catalog_snapshot_for_operator("docs_sse".to_owned())
        .await?
        .is_none());

    let trusted_client = CountingMcpClient::ready_with_catalog("docs_sse", 1, 1);
    let trusted = RuntimeTestBuilder::sqlite()
        .with_workspace_root(unique_workspace("mcp-sse-check-trusted")?)
        .build_sse_mcp_operator(
            trusted_client.clone(),
            Some(sse_mcp_trust_policy_for_test(
                "00000000-0000-0000-0000-000000000741",
                "mcp.docs_sse",
            )?),
        )
        .await?;

    let evidence = trusted
        .diagnostics()
        .check_mcp_server_for_operator("docs_sse")
        .await?;

    assert_eq!(evidence.runtime_state, "ready");
    assert_eq!(evidence.reason_code, "mcp.operator.check.succeeded");
    assert_eq!(evidence.transport, "sse");
    assert_eq!(evidence.network_egress_posture, "allowed");
    assert_eq!(evidence.tool_count, 1);
    assert_eq!(evidence.resource_count, 1);
    assert_eq!(trusted_client.initialize_count(), 1);

    let snapshot = trusted
        .extensions()
        .current_mcp_catalog_snapshot_for_operator("docs_sse".to_owned())
        .await?
        .expect("sse catalog snapshot");
    assert_eq!(snapshot.server_id, "docs_sse");
    assert_eq!(snapshot.tools.len(), 1);
    assert_eq!(snapshot.tools[0].name, "search_docs_0");
    assert!(snapshot.tools[0].read_only);

    let serialized = serde_json::to_string(&evidence)?;
    assert!(!serialized.contains("ACCESS_TOKEN_M2_SENTINEL"));
    assert!(!serialized.contains("RAW_SSE_EVENT_M2_SENTINEL"));
    assert!(!serialized.contains("Bearer"));
    Ok(())
}

#[tokio::test]
async fn mcp_sse_read_only_invoke_uses_existing_policy_and_redacted_audit_path() -> Result<()> {
    let mcp_client = CountingMcpClient::ready("docs_sse");
    let service = RuntimeTestBuilder::sqlite()
        .with_workspace_root(unique_workspace("mcp-sse-readonly-invoke")?)
        .build_sse_mcp_operator(
            mcp_client.clone(),
            Some(sse_mcp_trust_policy_for_test(
                "00000000-0000-0000-0000-000000000743",
                "mcp.docs_sse",
            )?),
        )
        .await?;

    service
        .diagnostics()
        .check_mcp_server_for_operator("docs_sse")
        .await?;

    let session = service.session().start_session().await?;
    let reply = service
        .session()
        .submit_prompt(
            session.session_id,
            "tool:mcp.docs_sse.search_docs_0 {\"query\":\"sse docs\"}".to_owned(),
        )
        .await?;
    let calls = service
        .task()
        .list_task_tool_calls(reply.task_id.clone())
        .await?;

    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert_eq!(mcp_client.initialize_count(), 1);
    assert_eq!(mcp_client.invoke_count(), 1);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].tool_name, "mcp.docs_sse.search_docs_0");

    let public_output = format!("{reply:?}{calls:?}");
    for secret in [
        "ACCESS_TOKEN_M2_SENTINEL",
        "RAW_SSE_EVENT_M2_SENTINEL",
        "Bearer",
    ] {
        assert!(
            !public_output.contains(secret),
            "public output leaked {secret}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn mcp_sse_catalog_becomes_stale_after_config_or_authorization_drift() -> Result<()> {
    let database_url = {
        let path = std::env::temp_dir().join(format!(
            "zen-agent-mcp-sse-stale-{}.sqlite3",
            uuid::Uuid::new_v4()
        ));
        format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
    };
    let workspace_root = unique_workspace("mcp-sse-stale-workspace")?;
    let original_client = CountingMcpClient::ready("docs_sse");
    let (original, _) = RuntimeTestBuilder::sqlite()
        .with_database_url(database_url.clone())
        .with_workspace_root(workspace_root.clone())
        .build_mcp_operator_with_config_and_store(
            original_client,
            McpOperatorConfigCatalogInput {
                configs: vec![sse_operator_config(
                    "docs_sse",
                    vec!["search_docs_0".to_owned()],
                )],
                errors: vec![],
            },
            vec![sse_mcp_trust_policy_for_test(
                "00000000-0000-0000-0000-000000000744",
                "mcp.docs_sse",
            )?],
        )
        .await?;

    original
        .diagnostics()
        .check_mcp_server_for_operator("docs_sse")
        .await?;
    assert!(original
        .extensions()
        .current_mcp_catalog_snapshot_for_operator("docs_sse".to_owned())
        .await?
        .is_some());

    let drifted_client = CountingMcpClient::ready("docs_sse");
    let (drifted, _) = RuntimeTestBuilder::sqlite()
        .with_database_url(database_url)
        .with_workspace_root(workspace_root)
        .build_mcp_operator_with_config_and_store(
            drifted_client.clone(),
            McpOperatorConfigCatalogInput {
                configs: vec![sse_operator_config(
                    "docs_sse",
                    vec!["search_docs_1".to_owned()],
                )],
                errors: vec![],
            },
            vec![sse_mcp_trust_policy_for_test(
                "00000000-0000-0000-0000-000000000744",
                "mcp.docs_sse",
            )?],
        )
        .await?;

    assert!(drifted
        .extensions()
        .current_mcp_catalog_snapshot_for_operator("docs_sse".to_owned())
        .await?
        .is_none());
    assert!(!drifted
        .list_visible_tools_for_model()
        .await?
        .iter()
        .any(|tool| tool.name == "mcp.docs_sse.search_docs_0"));

    let session = drifted.session().start_session().await?;
    let _invoke = drifted
        .session()
        .submit_prompt(
            session.session_id,
            "tool:mcp.docs_sse.search_docs_0 {\"query\":\"stale\"}".to_owned(),
        )
        .await
        .expect_err("stale SSE catalog must block invoke before transport");
    assert_eq!(drifted_client.invoke_count(), 0);
    Ok(())
}

#[tokio::test]
async fn mcp_sse_pkce_e2e_authorize_check_catalog_invoke_revoke_fail() -> Result<()> {
    let mcp_client = CountingMcpClient::ready_with_catalog("docs_sse", 1, 0);
    let workflow = Arc::new(RecordingOAuthWorkflow::refresh_success()?);
    let auth_store = Arc::new(FakeAuthorizationStore::default());
    let token_store = Arc::new(FakeTokenStore::default());
    let public_store = Arc::new(FakePublicOAuthStore::default());
    let callback_factory = Arc::new(FakePkceCallbackFactory::new());
    let service = build_pkce_sse_operator_app(
        mcp_client.clone(),
        workflow.clone(),
        auth_store.clone(),
        token_store.clone(),
        public_store.clone(),
        callback_factory.clone(),
        sse_pkce_operator_config(vec!["search_docs_0".to_owned()]),
        vec![sse_mcp_trust_policy_for_test(
            "00000000-0000-0000-0000-000000000760",
            "mcp.docs_sse",
        )?],
    )
    .await?;

    let started = service
        .mcp_authorization()
        .authorize_mcp_server_with_pkce_for_operator("docs_sse")
        .await?;
    callback_factory.set_callback(McpOAuthPkceCallback {
        authorization_code: "PKCE_CODE_M4_SSE_SENTINEL".to_owned(),
        state: workflow.latest_pkce_state().expect("pkce state"),
    });
    let completed = service
        .mcp_authorization()
        .wait_for_mcp_pkce_callback_for_operator(
            started.job_id.clone(),
            std::time::Duration::from_millis(50),
        )
        .await?;
    assert_eq!(completed.state, McpAuthorizationState::Authorized);
    assert_eq!(
        public_store.latest_pkce_state(),
        Some(McpOAuthPkceAuthorizationJobState::Authorized)
    );

    let check = service
        .diagnostics()
        .check_mcp_server_for_operator("docs_sse")
        .await?;
    assert_eq!(check.reason_code, "mcp.operator.check.succeeded");
    assert_eq!(check.transport, "sse");
    assert_eq!(mcp_client.initialize_count(), 1);

    let catalog = service
        .extensions()
        .current_mcp_catalog_snapshot_for_operator("docs_sse".to_owned())
        .await?
        .expect("current catalog");
    assert_eq!(catalog.tools.len(), 1);
    assert_eq!(catalog.tools[0].name, "search_docs_0");
    assert!(catalog.tools[0].read_only);

    let session = service.session().start_session().await?;
    let reply = service
        .session()
        .submit_prompt(
            session.session_id,
            "tool:mcp.docs_sse.search_docs_0 {\"query\":\"pkce sse\"}".to_owned(),
        )
        .await?;
    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert_eq!(mcp_client.invoke_count(), 1);

    service
        .mcp_authorization()
        .revoke_mcp_authorization_for_operator("docs_sse")
        .await?;
    let blocked_check = service
        .diagnostics()
        .check_mcp_server_for_operator("docs_sse")
        .await
        .expect_err("revoked authorization must block MCP check");
    assert!(blocked_check
        .to_string()
        .contains("mcp.authorization.revoked"));
    let blocked_invoke = service
        .session()
        .submit_prompt(
            service.session().start_session().await?.session_id,
            "tool:mcp.docs_sse.search_docs_0 {\"query\":\"revoked\"}".to_owned(),
        )
        .await
        .expect_err("revoked authorization must block invoke before MCP send");
    assert!(blocked_invoke
        .to_string()
        .contains("mcp.authorization.revoked"));
    assert_eq!(mcp_client.invoke_count(), 1);

    let public_output = format!("{started:?}{completed:?}{check:?}{catalog:?}{reply:?}");
    for sentinel in [
        "PKCE_CODE_M4_SSE_SENTINEL",
        "PKCE_STATE_M4_SSE_SENTINEL",
        "PKCE_VERIFIER_M4_SSE_SENTINEL",
        "ACCESS_TOKEN_OPERATOR_INITIAL",
        "REFRESH_TOKEN_OPERATOR_INITIAL",
        "RAW_SSE_EVENT_M2_SENTINEL",
        "Bearer",
    ] {
        assert!(
            !public_output.contains(sentinel),
            "public output leaked {sentinel}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn mcp_sse_pkce_e2e_rejects_config_metadata_trust_and_readonly_drift_before_send(
) -> Result<()> {
    let auth_store = Arc::new(FakeAuthorizationStore::default());
    let token_store = Arc::new(FakeTokenStore::default());
    let public_store = Arc::new(FakePublicOAuthStore::default());
    let workflow = Arc::new(RecordingOAuthWorkflow::refresh_success()?);
    let callback_factory = Arc::new(FakePkceCallbackFactory::new());

    let trust_revoked_client = CountingMcpClient::ready_with_catalog("docs_sse", 1, 0);
    let trust_revoked = build_pkce_sse_operator_app(
        trust_revoked_client.clone(),
        workflow.clone(),
        auth_store.clone(),
        token_store.clone(),
        public_store.clone(),
        callback_factory.clone(),
        sse_pkce_operator_config(vec!["search_docs_0".to_owned()]),
        vec![],
    )
    .await?;
    let trust_check = trust_revoked
        .diagnostics()
        .check_mcp_server_for_operator("docs_sse")
        .await?;
    assert_eq!(trust_check.reason_code, "mcp.trust.missing_policy");
    assert_eq!(trust_revoked_client.initialize_count(), 0);

    let readonly_drift_client = CountingMcpClient::with_catalog(
        "docs_sse",
        vec![McpToolDescriptor {
            name: "search_docs_0".to_owned(),
            description: "mutating drift".to_owned(),
            input_schema_json: r#"{"type":"object"}"#.to_owned(),
            read_only: false,
            read_only_hint: None,
        }],
        vec![],
    );
    let readonly_drift = build_pkce_sse_operator_app(
        readonly_drift_client.clone(),
        workflow.clone(),
        auth_store.clone(),
        token_store.clone(),
        public_store.clone(),
        callback_factory.clone(),
        sse_pkce_operator_config(vec!["search_docs_0".to_owned()]),
        vec![sse_mcp_trust_policy_for_test(
            "00000000-0000-0000-0000-000000000761",
            "mcp.docs_sse",
        )?],
    )
    .await?;
    let started = readonly_drift
        .mcp_authorization()
        .authorize_mcp_server_with_pkce_for_operator("docs_sse")
        .await?;
    callback_factory.set_callback(McpOAuthPkceCallback {
        authorization_code: "readonly-code".into(),
        state: workflow.latest_pkce_state().unwrap(),
    });
    readonly_drift
        .mcp_authorization()
        .wait_for_mcp_pkce_callback_for_operator(
            started.job_id,
            std::time::Duration::from_millis(50),
        )
        .await?;
    let readonly_check = readonly_drift
        .diagnostics()
        .check_mcp_server_for_operator("docs_sse")
        .await?;
    assert_eq!(readonly_check.tool_count, 1);
    let readonly_session = readonly_drift.session().start_session().await?;
    let readonly_invoke = readonly_drift
        .session()
        .submit_prompt(
            readonly_session.session_id,
            "tool:mcp.docs_sse.search_docs_0 {\"query\":\"readonly drift\"}".to_owned(),
        )
        .await
        .expect_err("non-read-only SSE catalog drift must block invoke before MCP send");
    let readonly_invoke_message = readonly_invoke.to_string();
    assert!(
        readonly_invoke_message.contains("policy rejected tool"),
        "{readonly_invoke_message}"
    );
    assert_eq!(readonly_drift_client.invoke_count(), 0);

    let allowlist_drift_client = CountingMcpClient::ready_with_catalog("docs_sse", 1, 0);
    let allowlist_drift = build_pkce_sse_operator_app(
        allowlist_drift_client.clone(),
        workflow.clone(),
        auth_store,
        token_store,
        public_store,
        callback_factory.clone(),
        sse_pkce_operator_config(vec!["other_tool".to_owned()]),
        vec![sse_mcp_trust_policy_for_test(
            "00000000-0000-0000-0000-000000000762",
            "mcp.docs_sse",
        )?],
    )
    .await?;
    let started = allowlist_drift
        .mcp_authorization()
        .authorize_mcp_server_with_pkce_for_operator("docs_sse")
        .await?;
    callback_factory.set_callback(McpOAuthPkceCallback {
        authorization_code: "allowlist-code".into(),
        state: workflow.latest_pkce_state().unwrap(),
    });
    allowlist_drift
        .mcp_authorization()
        .wait_for_mcp_pkce_callback_for_operator(
            started.job_id,
            std::time::Duration::from_millis(50),
        )
        .await?;
    let allowlist_check = allowlist_drift
        .diagnostics()
        .check_mcp_server_for_operator("docs_sse")
        .await?;
    assert_eq!(allowlist_check.tool_count, 1);
    let allowlist_session = allowlist_drift.session().start_session().await?;
    let allowlist_invoke = allowlist_drift
        .session()
        .submit_prompt(
            allowlist_session.session_id,
            "tool:mcp.docs_sse.search_docs_0 {\"query\":\"allowlist drift\"}".to_owned(),
        )
        .await
        .expect_err("allowlist drift must block invoke before MCP send");
    let allowlist_invoke_message = allowlist_invoke.to_string();
    assert!(
        allowlist_invoke_message.contains("policy rejected tool"),
        "{allowlist_invoke_message}"
    );
    assert_eq!(allowlist_drift_client.invoke_count(), 0);
    Ok(())
}

#[tokio::test]
async fn mcp_operator_http_check_records_transport_evidence_without_secret_values() -> Result<()> {
    let service = RuntimeTestBuilder::sqlite()
        .with_workspace_root(unique_workspace("mcp-http-check-evidence")?)
        .build_http_mcp_operator(
            CountingMcpClient::ready_with_catalog("docs_http", 2, 1),
            Some(http_mcp_trust_policy_for_test(
                "00000000-0000-0000-0000-000000000722",
                "mcp.docs_http",
            )?),
        )
        .await?;

    let evidence = service
        .diagnostics()
        .check_mcp_server_for_operator("docs_http")
        .await?;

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

    let inspected = service
        .extensions()
        .inspect_mcp_server_for_operator("docs_http".to_owned())
        .await?;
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
    let service = RuntimeTestBuilder::sqlite()
        .with_workspace_root(unique_workspace("mcp-http-check-unauthorized")?)
        .build_http_mcp_operator(
            CountingMcpClient::initialize_error("docs_http", "MCP HTTP unauthorized"),
            Some(http_mcp_trust_policy_for_test(
                "00000000-0000-0000-0000-000000000723",
                "mcp.docs_http",
            )?),
        )
        .await?;

    let evidence = service
        .diagnostics()
        .check_mcp_server_for_operator("docs_http")
        .await?;

    assert_eq!(evidence.runtime_state, "degraded");
    assert_eq!(evidence.reason_code, "mcp.operator.transport.unauthorized");
    assert_eq!(
        evidence.transport_error_category.as_deref(),
        Some("unauthorized")
    );
    Ok(())
}

#[tokio::test]
async fn mcp_operator_http_check_records_missing_credential_category() -> Result<()> {
    let service = RuntimeTestBuilder::sqlite()
        .with_workspace_root(unique_workspace("mcp-http-check-missing-credential")?)
        .build_http_mcp_operator(
            CountingMcpClient::initialize_error(
                "docs_http",
                "mcp.operator.credential.missing: credential.mcp.docs",
            ),
            Some(http_mcp_trust_policy_for_test(
                "00000000-0000-0000-0000-000000000724",
                "mcp.docs_http",
            )?),
        )
        .await?;

    let evidence = service
        .diagnostics()
        .check_mcp_server_for_operator("docs_http")
        .await?;

    assert_eq!(evidence.runtime_state, "degraded");
    assert_eq!(evidence.reason_code, "mcp.operator.credential.missing");
    assert_eq!(
        evidence.transport_error_category.as_deref(),
        Some("credential_missing")
    );
    let inspected = service
        .extensions()
        .inspect_mcp_server_for_operator("docs_http".to_owned())
        .await?;
    assert_eq!(
        inspected.next_action.as_deref(),
        Some("Set ZEN_AGENT_MCP_DOCS_TOKEN, then run mcp check.")
    );
    Ok(())
}

#[tokio::test]
async fn oauth_registration_is_public_operator_state_and_changes_config_digest() -> Result<()> {
    let mcp_client = CountingMcpClient::ready("docs_http");
    let (service, _) = RuntimeTestBuilder::sqlite()
        .with_workspace_root(unique_workspace("mcp-oauth-registration-operator")?)
        .build_mcp_operator_with_config_and_store(
            mcp_client.clone(),
            McpOperatorConfigCatalogInput {
                configs: vec![oauth_http_operator_config("docs_http", "zen-agent-cli")],
                errors: vec![],
            },
            vec![http_mcp_trust_policy_for_test(
                "00000000-0000-0000-0000-000000000734",
                "mcp.docs_http",
            )?],
        )
        .await?;

    let listed = service.extensions().list_mcp_servers_for_operator().await?;
    let docs = listed
        .iter()
        .find(|server| server.server_id == "docs_http")
        .expect("docs_http listed");
    assert_eq!(
        docs.oauth_registration
            .as_ref()
            .map(|oauth| oauth.client_id.as_str()),
        Some("zen-agent-cli")
    );
    assert_eq!(mcp_client.initialize_count(), 0);

    let inspected = service
        .extensions()
        .inspect_mcp_server_for_operator("docs_http".to_owned())
        .await?;
    assert_eq!(
        inspected
            .oauth_registration
            .as_ref()
            .map(|oauth| oauth.scopes.as_slice()),
        Some(&["mcp.read".to_owned()][..])
    );
    assert_eq!(mcp_client.initialize_count(), 0);

    let (changed, _) = RuntimeTestBuilder::sqlite()
        .with_workspace_root(unique_workspace("mcp-oauth-registration-changed")?)
        .build_mcp_operator_with_config_and_store(
            CountingMcpClient::ready("docs_http"),
            McpOperatorConfigCatalogInput {
                configs: vec![oauth_http_operator_config("docs_http", "changed-client")],
                errors: vec![],
            },
            vec![http_mcp_trust_policy_for_test(
                "00000000-0000-0000-0000-000000000735",
                "mcp.docs_http",
            )?],
        )
        .await?;
    let changed_snapshot = changed
        .extensions()
        .inspect_mcp_server_for_operator("docs_http".to_owned())
        .await?;
    assert_ne!(inspected.config_digest, changed_snapshot.config_digest);
    Ok(())
}

#[tokio::test]
async fn oauth_registration_keeps_trust_next_action_precedence() -> Result<()> {
    let mcp_client = CountingMcpClient::ready("docs_http");
    let (service, _) = RuntimeTestBuilder::sqlite()
        .with_workspace_root(unique_workspace("mcp-oauth-registration-trust-first")?)
        .build_mcp_operator_with_config_and_store(
            mcp_client.clone(),
            McpOperatorConfigCatalogInput {
                configs: vec![oauth_http_operator_config("docs_http", "zen-agent-cli")],
                errors: vec![],
            },
            vec![],
        )
        .await?;

    let evidence = service
        .diagnostics()
        .check_mcp_server_for_operator("docs_http")
        .await?;
    assert_eq!(evidence.reason_code, "mcp.trust.missing_policy");
    assert_eq!(mcp_client.initialize_count(), 0);

    let inspected = service
        .extensions()
        .inspect_mcp_server_for_operator("docs_http".to_owned())
        .await?;
    assert_eq!(
        inspected.next_action.as_deref(),
        Some("external-source-trust upsert --source-kind mcp --source-id mcp.docs_http --transport http --allow-network-egress")
    );
    Ok(())
}

#[tokio::test]
async fn authorization_refresh_before_check_runs_once_before_mcp_connect() -> Result<()> {
    let mcp_client = CountingMcpClient::ready("docs_http");
    let workflow = Arc::new(RecordingOAuthWorkflow::refresh_success()?);
    let auth_store = Arc::new(FakeAuthorizationStore::default());
    let token_store = Arc::new(FakeTokenStore::default());
    let device_store = Arc::new(FakePublicOAuthStore::default());
    let service = build_oauth_operator_app(
        mcp_client.clone(),
        workflow.clone(),
        auth_store.clone(),
        token_store.clone(),
        device_store.clone(),
    )
    .await?;

    service
        .mcp_authorization()
        .authorize_mcp_server_for_operator("docs_http")
        .await?;
    let job_id = device_store.latest_job_id().expect("device job");
    service
        .mcp_authorization()
        .poll_mcp_authorization_for_operator(job_id)
        .await?;
    auth_store.mark_latest_for_test(
        McpAuthorizationState::RefreshRequired,
        Some("mcp.authorization.refresh_required".to_owned()),
    );

    let evidence = service
        .diagnostics()
        .check_mcp_server_for_operator("docs_http")
        .await?;

    assert_eq!(evidence.reason_code, "mcp.operator.check.succeeded");
    assert_eq!(workflow.refresh_count(), 1);
    assert_eq!(mcp_client.initialize_count(), 1);
    assert_eq!(
        auth_store.latest_state(),
        Some(McpAuthorizationState::Authorized)
    );
    assert_eq!(
        token_store.latest_access_token_secret().as_deref(),
        Some("ACCESS_TOKEN_OPERATOR_REFRESHED")
    );
    Ok(())
}

#[tokio::test]
async fn authorization_refresh_failure_blocks_check_before_mcp_connect() -> Result<()> {
    let mcp_client = CountingMcpClient::ready("docs_http");
    let workflow = Arc::new(RecordingOAuthWorkflow::refresh_failure());
    let auth_store = Arc::new(FakeAuthorizationStore::default());
    let token_store = Arc::new(FakeTokenStore::default());
    let device_store = Arc::new(FakePublicOAuthStore::default());
    let service = build_oauth_operator_app(
        mcp_client.clone(),
        workflow.clone(),
        auth_store.clone(),
        token_store,
        device_store.clone(),
    )
    .await?;

    service
        .mcp_authorization()
        .authorize_mcp_server_for_operator("docs_http")
        .await?;
    let job_id = device_store.latest_job_id().expect("device job");
    service
        .mcp_authorization()
        .poll_mcp_authorization_for_operator(job_id)
        .await?;
    auth_store.mark_latest_for_test(
        McpAuthorizationState::RefreshRequired,
        Some("mcp.authorization.refresh_required".to_owned()),
    );

    let evidence = service
        .diagnostics()
        .check_mcp_server_for_operator("docs_http")
        .await?;

    assert_eq!(evidence.runtime_state, "blocked");
    assert_eq!(evidence.reason_code, "mcp.authorization.refresh_failed");
    assert_eq!(workflow.refresh_count(), 1);
    assert_eq!(mcp_client.initialize_count(), 0);
    assert_eq!(
        auth_store.latest_state(),
        Some(McpAuthorizationState::RefreshRequired)
    );
    Ok(())
}

#[tokio::test]
async fn authorization_refresh_before_resource_read_runs_once_before_mcp_read() -> Result<()> {
    let mcp_client = CountingMcpClient::ready("docs_http");
    let workflow = Arc::new(RecordingOAuthWorkflow::refresh_success()?);
    let auth_store = Arc::new(FakeAuthorizationStore::default());
    let token_store = Arc::new(FakeTokenStore::default());
    let device_store = Arc::new(FakePublicOAuthStore::default());
    let service = build_oauth_operator_app(
        mcp_client,
        workflow.clone(),
        auth_store.clone(),
        token_store,
        device_store.clone(),
    )
    .await?;

    service
        .mcp_authorization()
        .authorize_mcp_server_for_operator("docs_http")
        .await?;
    let job_id = device_store.latest_job_id().expect("device job");
    service
        .mcp_authorization()
        .poll_mcp_authorization_for_operator(job_id)
        .await?;
    auth_store.mark_latest_for_test(
        McpAuthorizationState::RefreshRequired,
        Some("mcp.authorization.refresh_required".to_owned()),
    );

    let read = service
        .read_mcp_resource_for_test(zen_agent_app::ReadMcpResourceRequest {
            server_id: "docs_http".to_owned(),
            resource_uri: "https://mcp.example.test/resources/readme-0".to_owned(),
            allowed_uri_prefixes: vec![
                "mcp://docs_http/https://mcp.example.test/resources/".to_owned()
            ],
            max_result_bytes: 1024,
        })
        .await?;

    assert_eq!(read.reason_code, "mcp.resource.read_succeeded");
    assert_eq!(workflow.refresh_count(), 1);
    assert_eq!(
        auth_store.latest_state(),
        Some(McpAuthorizationState::Authorized)
    );
    Ok(())
}

#[tokio::test]
async fn authorization_refresh_before_tool_invoke_runs_once_before_mcp_call() -> Result<()> {
    let mcp_client = CountingMcpClient::ready("docs_http");
    let workflow = Arc::new(RecordingOAuthWorkflow::refresh_success()?);
    let auth_store = Arc::new(FakeAuthorizationStore::default());
    let token_store = Arc::new(FakeTokenStore::default());
    let device_store = Arc::new(FakePublicOAuthStore::default());
    let service = build_oauth_operator_app(
        mcp_client.clone(),
        workflow.clone(),
        auth_store.clone(),
        token_store,
        device_store.clone(),
    )
    .await?;

    service
        .mcp_authorization()
        .authorize_mcp_server_for_operator("docs_http")
        .await?;
    let job_id = device_store.latest_job_id().expect("device job");
    service
        .mcp_authorization()
        .poll_mcp_authorization_for_operator(job_id)
        .await?;
    service
        .diagnostics()
        .check_mcp_server_for_operator("docs_http")
        .await?;
    assert_eq!(workflow.refresh_count(), 0);

    auth_store.mark_latest_for_test(
        McpAuthorizationState::RefreshRequired,
        Some("mcp.authorization.refresh_required".to_owned()),
    );
    let session = service.session().start_session().await?;
    let reply = service
        .session()
        .submit_prompt(
            session.session_id.clone(),
            "tool:mcp.docs_http.search_docs_0 {\"query\":\"hello\"}".to_owned(),
        )
        .await?;

    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert_eq!(workflow.refresh_count(), 1);
    assert_eq!(mcp_client.invoke_count(), 1);
    assert_eq!(
        auth_store.latest_state(),
        Some(McpAuthorizationState::Authorized)
    );
    Ok(())
}

#[tokio::test]
async fn oauth_http_mcp_e2e_authorize_check_catalog_and_bounded_invoke() -> Result<()> {
    let mcp_client = CountingMcpClient::ready("docs_http");
    let workflow = Arc::new(RecordingOAuthWorkflow::refresh_success()?);
    let auth_store = Arc::new(FakeAuthorizationStore::default());
    let token_store = Arc::new(FakeTokenStore::default());
    let device_store = Arc::new(FakePublicOAuthStore::default());
    let service = build_oauth_operator_app(
        mcp_client.clone(),
        workflow.clone(),
        auth_store.clone(),
        token_store,
        device_store.clone(),
    )
    .await?;

    service
        .mcp_authorization()
        .authorize_mcp_server_for_operator("docs_http")
        .await?;
    let job_id = device_store.latest_job_id().expect("device job");
    service
        .mcp_authorization()
        .poll_mcp_authorization_for_operator(job_id)
        .await?;

    let status = service
        .mcp_authorization()
        .mcp_authorization_status_for_operator("docs_http")
        .await?;
    assert_eq!(
        status.authorization_state,
        Some(McpAuthorizationState::Authorized)
    );
    assert_eq!(status.redaction_marker, "REDACTED");

    let check = service
        .diagnostics()
        .check_mcp_server_for_operator("docs_http")
        .await?;
    assert_eq!(check.reason_code, "mcp.operator.check.succeeded");
    assert!(workflow.refresh_count() <= 1);

    let catalog = service
        .extensions()
        .current_mcp_catalog_snapshot_for_operator("docs_http".to_owned())
        .await?
        .expect("current catalog snapshot");
    assert_eq!(catalog.tools.len(), 1);
    assert_eq!(catalog.tools[0].name, "search_docs_0");
    assert!(catalog.tools[0].read_only);
    assert_eq!(catalog.resources.len(), 1);
    assert!(catalog.resources[0]
        .uri
        .starts_with("https://mcp.example.test/resources/"));

    auth_store.mark_latest_for_test(
        McpAuthorizationState::RefreshRequired,
        Some("mcp.authorization.refresh_required".to_owned()),
    );
    let session = service.session().start_session().await?;
    let reply = service
        .session()
        .submit_prompt(
            session.session_id,
            "tool:mcp.docs_http.search_docs_0 {\"query\":\"e2e\"}".to_owned(),
        )
        .await?;

    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert_eq!(workflow.refresh_count(), 1);
    assert_eq!(mcp_client.initialize_count(), 1);
    assert_eq!(mcp_client.invoke_count(), 1);
    assert_eq!(
        auth_store.latest_state(),
        Some(McpAuthorizationState::Authorized)
    );

    let public_output = format!("{status:?}{check:?}{catalog:?}{reply:?}");
    for secret in [
        "ACCESS_TOKEN_OPERATOR_INITIAL",
        "REFRESH_TOKEN_OPERATOR_INITIAL",
        "ACCESS_TOKEN_OPERATOR_REFRESHED",
        "REFRESH_TOKEN_OPERATOR_REFRESHED",
        "OPERATOR-CODE",
        "DEVICE-CODE-M4",
        "CLIENT-SECRET-M4",
        "RAW-PROVIDER-BODY-M4",
    ] {
        assert!(
            !public_output.contains(secret),
            "public output leaked {secret}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn oauth_http_mcp_e2e_failure_revoked_blocks_check_and_invoke_before_transport() -> Result<()>
{
    let mcp_client = CountingMcpClient::ready("docs_http");
    let workflow = Arc::new(RecordingOAuthWorkflow::refresh_success()?);
    let auth_store = Arc::new(FakeAuthorizationStore::default());
    let token_store = Arc::new(FakeTokenStore::default());
    let device_store = Arc::new(FakePublicOAuthStore::default());
    let service = build_oauth_operator_app(
        mcp_client.clone(),
        workflow,
        auth_store.clone(),
        token_store,
        device_store.clone(),
    )
    .await?;

    service
        .mcp_authorization()
        .authorize_mcp_server_for_operator("docs_http")
        .await?;
    let job_id = device_store.latest_job_id().expect("device job");
    service
        .mcp_authorization()
        .poll_mcp_authorization_for_operator(job_id)
        .await?;
    service
        .mcp_authorization()
        .revoke_mcp_authorization_for_operator("docs_http")
        .await?;

    let check = service
        .diagnostics()
        .check_mcp_server_for_operator("docs_http")
        .await
        .expect_err("revoked authorization must block MCP check");
    assert!(check.to_string().contains("mcp.authorization.revoked"));

    let session = service.session().start_session().await?;
    let invoke = service
        .session()
        .submit_prompt(
            session.session_id,
            "tool:mcp.docs_http.search_docs_0 {\"query\":\"revoked\"}".to_owned(),
        )
        .await
        .expect_err("revoked authorization must block MCP invoke");
    assert!(invoke.to_string().contains("mcp.authorization.revoked"));
    assert_eq!(mcp_client.initialize_count(), 0);
    assert_eq!(mcp_client.invoke_count(), 0);
    Ok(())
}

#[tokio::test]
async fn authorization_state_projects_into_operator_snapshots_without_refresh() -> Result<()> {
    let mcp_client = CountingMcpClient::ready("docs_http");
    let workflow = Arc::new(RecordingOAuthWorkflow::refresh_success()?);
    let auth_store = Arc::new(FakeAuthorizationStore::default());
    let token_store = Arc::new(FakeTokenStore::default());
    let device_store = Arc::new(FakePublicOAuthStore::default());
    let service = build_oauth_operator_app(
        mcp_client,
        workflow.clone(),
        auth_store.clone(),
        token_store,
        device_store.clone(),
    )
    .await?;

    service
        .mcp_authorization()
        .authorize_mcp_server_for_operator("docs_http")
        .await?;
    let job_id = device_store.latest_job_id().expect("device job");
    service
        .mcp_authorization()
        .poll_mcp_authorization_for_operator(job_id)
        .await?;
    service
        .mcp_authorization()
        .revoke_mcp_authorization_for_operator("docs_http")
        .await?;

    let inspected = service
        .extensions()
        .inspect_mcp_server_for_operator("docs_http".to_owned())
        .await?;

    assert_eq!(inspected.authorization_state.as_deref(), Some("revoked"));
    assert_eq!(
        inspected.authorization_reason_code.as_deref(),
        Some("mcp.authorization.revoked")
    );
    assert_eq!(inspected.authorization_expiry.as_deref(), Some("no_expiry"));
    assert_eq!(
        inspected.authorization_redaction_marker.as_deref(),
        Some("REDACTED")
    );
    assert_eq!(
        inspected.next_action.as_deref(),
        Some("mcp authorize docs_http")
    );
    assert_eq!(workflow.refresh_count(), 0);

    let listed = service.extensions().list_mcp_servers_for_operator().await?;
    let docs = listed
        .iter()
        .find(|server| server.server_id == "docs_http")
        .expect("docs_http listed");
    assert_eq!(docs.authorization_state.as_deref(), Some("revoked"));
    assert_eq!(
        docs.authorization_reason_code.as_deref(),
        Some("mcp.authorization.revoked")
    );
    assert_eq!(workflow.refresh_count(), 0);
    Ok(())
}

#[tokio::test]
async fn oauth_passive_operator_surfaces_do_not_refresh_authorization() -> Result<()> {
    let mcp_client = CountingMcpClient::ready("docs_http");
    let workflow = Arc::new(RecordingOAuthWorkflow::refresh_success()?);
    let auth_store = Arc::new(FakeAuthorizationStore::default());
    let token_store = Arc::new(FakeTokenStore::default());
    let device_store = Arc::new(FakePublicOAuthStore::default());
    let service = build_oauth_operator_app(
        mcp_client,
        workflow.clone(),
        auth_store,
        token_store,
        device_store,
    )
    .await?;

    let _ = service.extensions().list_mcp_servers_for_operator().await?;
    let _ = service
        .extensions()
        .inspect_mcp_server_for_operator("docs_http".to_owned())
        .await?;
    let _ = service
        .get_readiness(zen_agent_app::ReadinessRequest::default())
        .await?;

    assert_eq!(workflow.refresh_count(), 0);
    Ok(())
}

#[tokio::test]
async fn authorization_state_projects_into_readiness_without_refresh() -> Result<()> {
    let workspace = unique_workspace("mcp-oauth-readiness-projection")?;
    write_oauth_http_mcp_config(&workspace)?;
    let mcp_client = CountingMcpClient::ready("docs_http");
    let workflow = Arc::new(RecordingOAuthWorkflow::refresh_success()?);
    let auth_store = Arc::new(FakeAuthorizationStore::default());
    let token_store = Arc::new(FakeTokenStore::default());
    let device_store = Arc::new(FakePublicOAuthStore::default());
    let service = build_oauth_operator_app_with_workspace(
        workspace,
        mcp_client,
        workflow.clone(),
        auth_store,
        token_store,
        device_store.clone(),
    )
    .await?;

    service
        .mcp_authorization()
        .authorize_mcp_server_for_operator("docs_http")
        .await?;
    let job_id = device_store.latest_job_id().expect("device job");
    service
        .mcp_authorization()
        .poll_mcp_authorization_for_operator(job_id)
        .await?;
    service
        .mcp_authorization()
        .revoke_mcp_authorization_for_operator("docs_http")
        .await?;

    let readiness = service
        .get_readiness(zen_agent_app::ReadinessRequest::default())
        .await?;
    let mcp = readiness
        .checks
        .iter()
        .find(|check| check.check_id == "mcp.static_config")
        .expect("mcp readiness");
    let evidence: serde_json::Value = serde_json::from_str(&mcp.evidence_json)?;
    let server = evidence["mcp_servers"]
        .as_array()
        .and_then(|servers| {
            servers
                .iter()
                .find(|server| server["server_id"] == "docs_http")
        })
        .expect("docs_http readiness server");

    assert_eq!(server["authorization_state"], "revoked");
    assert_eq!(
        server["authorization_reason_code"],
        "mcp.authorization.revoked"
    );
    assert_eq!(server["authorization_expiry"], "no_expiry");
    assert_eq!(server["authorization_redaction_marker"], "REDACTED");
    assert_eq!(server["next_action"], "mcp authorize docs_http");
    assert_eq!(
        evidence["mcp_next_actions"]
            .as_array()
            .expect("mcp next actions")
            .first()
            .and_then(|value| value.as_str()),
        Some("mcp authorize docs_http")
    );
    assert_eq!(workflow.refresh_count(), 0);
    Ok(())
}

#[tokio::test]
async fn device_pending_projects_authorization_status_action_without_refresh() -> Result<()> {
    let workspace = unique_workspace("mcp-oauth-device-pending-projection")?;
    write_oauth_http_mcp_config(&workspace)?;
    let mcp_client = CountingMcpClient::ready("docs_http");
    let workflow = Arc::new(RecordingOAuthWorkflow::refresh_success()?);
    let auth_store = Arc::new(FakeAuthorizationStore::default());
    let token_store = Arc::new(FakeTokenStore::default());
    let device_store = Arc::new(FakePublicOAuthStore::default());
    let service = build_oauth_operator_app_with_workspace(
        workspace,
        mcp_client,
        workflow.clone(),
        auth_store,
        token_store,
        device_store,
    )
    .await?;

    service
        .mcp_authorization()
        .authorize_mcp_server_for_operator("docs_http")
        .await?;

    let inspected = service
        .extensions()
        .inspect_mcp_server_for_operator("docs_http".to_owned())
        .await?;
    assert_eq!(
        inspected.authorization_state.as_deref(),
        Some("device_pending")
    );
    assert_eq!(
        inspected.authorization_reason_code.as_deref(),
        Some("mcp.authorization.device_pending")
    );
    assert_eq!(inspected.authorization_expiry.as_deref(), Some("current"));
    assert_eq!(
        inspected.authorization_redaction_marker.as_deref(),
        Some("REDACTED")
    );
    assert_eq!(
        inspected.next_action.as_deref(),
        Some("mcp authorization-status docs_http")
    );

    let readiness = service
        .get_readiness(zen_agent_app::ReadinessRequest::default())
        .await?;
    let evidence = mcp_static_readiness_evidence(&readiness)?;
    let server = mcp_static_readiness_server(&evidence, "docs_http");
    assert_eq!(server["authorization_state"], "device_pending");
    assert_eq!(
        server["authorization_reason_code"],
        "mcp.authorization.device_pending"
    );
    assert_eq!(server["authorization_expiry"], "current");
    assert_eq!(server["next_action"], "mcp authorization-status docs_http");
    assert_eq!(workflow.refresh_count(), 0);
    Ok(())
}

#[tokio::test]
async fn authorized_state_retains_mcp_check_action_in_readiness() -> Result<()> {
    let workspace = unique_workspace("mcp-oauth-authorized-readiness-action")?;
    write_oauth_http_mcp_config(&workspace)?;
    let mcp_client = CountingMcpClient::ready("docs_http");
    let workflow = Arc::new(RecordingOAuthWorkflow::refresh_success()?);
    let auth_store = Arc::new(FakeAuthorizationStore::default());
    let token_store = Arc::new(FakeTokenStore::default());
    let device_store = Arc::new(FakePublicOAuthStore::default());
    let service = build_oauth_operator_app_with_workspace(
        workspace,
        mcp_client,
        workflow.clone(),
        auth_store,
        token_store,
        device_store.clone(),
    )
    .await?;

    service
        .mcp_authorization()
        .authorize_mcp_server_for_operator("docs_http")
        .await?;
    let job_id = device_store.latest_job_id().expect("device job");
    service
        .mcp_authorization()
        .poll_mcp_authorization_for_operator(job_id)
        .await?;

    let readiness = service
        .get_readiness(zen_agent_app::ReadinessRequest::default())
        .await?;
    let evidence = mcp_static_readiness_evidence(&readiness)?;
    let server = mcp_static_readiness_server(&evidence, "docs_http");
    assert_eq!(server["authorization_state"], "authorized");
    assert_eq!(
        server["authorization_reason_code"],
        "mcp.authorization.authorized"
    );
    assert_eq!(server["authorization_expiry"], "no_expiry");
    assert_eq!(server["next_action"], "mcp check docs_http");
    assert_eq!(
        evidence["mcp_next_actions"]
            .as_array()
            .expect("mcp next actions")
            .first()
            .and_then(|value| value.as_str()),
        Some("mcp check docs_http")
    );
    assert_eq!(workflow.refresh_count(), 0);
    Ok(())
}

#[tokio::test]
async fn runtime_declared_stdio_setup_needed_records_runtime_evidence_without_startup() -> Result<()>
{
    let mcp_client = CountingMcpClient::ready("runtime_docs");
    let service = RuntimeTestBuilder::sqlite()
        .with_workspace_root(unique_workspace("mcp-runtime-setup-needed")?)
        .build_runtime_mcp_operator(mcp_client.clone())
        .await?;

    let evidence = service
        .diagnostics()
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

#[tokio::test]
async fn stdio_catalog_snapshot_is_not_created_without_contextful_session() -> Result<()> {
    let service = RuntimeTestBuilder::sqlite()
        .with_workspace_root(unique_workspace("mcp-catalog-snapshot-check")?)
        .build_mcp_operator()
        .await?;

    assert_eq!(
        service
            .extensions()
            .current_mcp_catalog_snapshot_for_operator("docs".to_owned())
            .await
            .unwrap_err()
            .to_string(),
        "mcp.stdio_session_context_required"
    );

    let evidence = service
        .diagnostics()
        .check_mcp_server_for_operator("docs")
        .await?;
    assert_eq!(evidence.runtime_state, "blocked");
    assert_eq!(evidence.reason_code, "mcp.stdio_session_context_required");
    assert_eq!(
        service
            .extensions()
            .current_mcp_catalog_snapshot_for_operator("docs".to_owned())
            .await
            .unwrap_err()
            .to_string(),
        "mcp.stdio_session_context_required"
    );
    Ok(())
}

#[tokio::test]
async fn catalog_snapshot_preserves_mutation_metadata_and_keeps_prior_snapshot_on_failed_check(
) -> Result<()> {
    let mcp_client = CountingMcpClient::with_catalog(
        "docs_http",
        vec![
            McpToolDescriptor {
                name: "bad name".to_owned(),
                description: "Bad".to_owned(),
                input_schema_json: r#"{"type":"object"}"#.to_owned(),
                read_only: true,
                read_only_hint: None,
            },
            McpToolDescriptor {
                name: "write_docs".to_owned(),
                description: "Write".to_owned(),
                input_schema_json: r#"{"type":"object"}"#.to_owned(),
                read_only: false,
                read_only_hint: None,
            },
            McpToolDescriptor {
                name: "search_docs_0".to_owned(),
                description: "Search".to_owned(),
                input_schema_json: r#"{"type":"object"}"#.to_owned(),
                read_only: true,
                read_only_hint: None,
            },
        ],
        vec![McpResourceDescriptor {
            uri: "https://mcp.example.test/resources/readme-0".to_owned(),
            name: "Readme".to_owned(),
            content_type: Some("text/markdown".to_owned()),
        }],
    );
    let service = RuntimeTestBuilder::sqlite()
        .with_workspace_root(unique_workspace("mcp-catalog-sanitize")?)
        .build_http_mcp_operator(
            mcp_client.clone(),
            Some(http_mcp_trust_policy_for_test(
                "00000000-0000-0000-0000-000000000725",
                "mcp.docs_http",
            )?),
        )
        .await?;

    let first = service
        .diagnostics()
        .check_mcp_server_for_operator("docs_http")
        .await?;
    assert_eq!(first.reason_code, "mcp.operator.check.succeeded");
    let snapshot = service
        .extensions()
        .current_mcp_catalog_snapshot_for_operator("docs_http".to_owned())
        .await?
        .expect("sanitized snapshot");
    assert_eq!(snapshot.tool_count, 2);
    assert_eq!(snapshot.degraded_tool_count, 1);
    assert_eq!(snapshot.tools[0].name, "write_docs");
    assert!(!snapshot.tools[0].read_only);
    assert_eq!(snapshot.tools[1].name, "search_docs_0");
    assert!(snapshot.tools[1].read_only);

    let failing = RuntimeTestBuilder::sqlite()
        .with_workspace_root(unique_workspace("mcp-catalog-failed-check")?)
        .build_http_mcp_operator(
            CountingMcpClient::initialize_error("docs_http", "MCP HTTP unauthorized"),
            Some(http_mcp_trust_policy_for_test(
                "00000000-0000-0000-0000-000000000726",
                "mcp.docs_http",
            )?),
        )
        .await?;
    let _ = failing
        .diagnostics()
        .check_mcp_server_for_operator("docs_http")
        .await?;

    let unchanged = service
        .extensions()
        .current_mcp_catalog_snapshot_for_operator("docs_http".to_owned())
        .await?
        .expect("prior snapshot remains");
    assert_eq!(unchanged.tools, snapshot.tools);
    Ok(())
}

#[derive(Debug, Clone)]
struct CountingMcpClient {
    server_id: String,
    initialize_count: Arc<AtomicUsize>,
    invoke_count: Arc<AtomicUsize>,
    tools: Vec<McpToolDescriptor>,
    resources: Vec<McpResourceDescriptor>,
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
        Self::with_catalog(
            server_id,
            (0..tool_count)
                .map(|index| McpToolDescriptor {
                    name: format!("search_docs_{index}"),
                    description: "Search docs".to_owned(),
                    input_schema_json: r#"{"type":"object"}"#.to_owned(),
                    read_only: true,
                    read_only_hint: None,
                })
                .collect(),
            (0..resource_count)
                .map(|index| McpResourceDescriptor {
                    uri: format!("https://mcp.example.test/resources/readme-{index}"),
                    name: "Readme".to_owned(),
                    content_type: Some("text/markdown".to_owned()),
                })
                .collect(),
        )
    }

    fn with_catalog(
        server_id: impl Into<String>,
        tools: Vec<McpToolDescriptor>,
        resources: Vec<McpResourceDescriptor>,
    ) -> Arc<Self> {
        Arc::new(Self {
            server_id: server_id.into(),
            initialize_count: Arc::new(AtomicUsize::new(0)),
            invoke_count: Arc::new(AtomicUsize::new(0)),
            tools,
            resources,
            initialize_error: None,
        })
    }

    fn initialize_error(server_id: impl Into<String>, message: impl Into<String>) -> Arc<Self> {
        Arc::new(Self {
            server_id: server_id.into(),
            initialize_count: Arc::new(AtomicUsize::new(0)),
            invoke_count: Arc::new(AtomicUsize::new(0)),
            tools: Vec::new(),
            resources: Vec::new(),
            initialize_error: Some(message.into()),
        })
    }

    fn initialize_count(&self) -> usize {
        self.initialize_count.load(Ordering::SeqCst)
    }

    fn invoke_count(&self) -> usize {
        self.invoke_count.load(Ordering::SeqCst)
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
        Ok(self.tools.clone())
    }

    async fn list_resources(
        &self,
        request: McpListResourcesRequest,
    ) -> Result<Vec<McpResourceDescriptor>> {
        if request.server_id != self.server_id {
            return Err(anyhow!("unknown MCP server: {}", request.server_id));
        }
        Ok(self.resources.clone())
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
        self.invoke_count.fetch_add(1, Ordering::SeqCst);
        Ok(McpInvokeToolResult {
            is_error: false,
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
            state: "ready".to_owned(),
            message: "initialized".to_owned(),
        })
    }

    async fn close(&self, _server_id: &str) -> Result<()> {
        Ok(())
    }
}

async fn build_oauth_operator_app(
    mcp_client: Arc<CountingMcpClient>,
    workflow: Arc<RecordingOAuthWorkflow>,
    auth_store: Arc<FakeAuthorizationStore>,
    token_store: Arc<FakeTokenStore>,
    device_store: Arc<FakePublicOAuthStore>,
) -> Result<zen_agent_app::ZenAgentApp> {
    build_oauth_operator_app_with_workspace(
        unique_workspace("mcp-oauth-preflight")?,
        mcp_client,
        workflow,
        auth_store,
        token_store,
        device_store,
    )
    .await
}

async fn build_oauth_operator_app_with_workspace(
    workspace_root: std::path::PathBuf,
    mcp_client: Arc<CountingMcpClient>,
    workflow: Arc<RecordingOAuthWorkflow>,
    auth_store: Arc<FakeAuthorizationStore>,
    token_store: Arc<FakeTokenStore>,
    device_store: Arc<FakePublicOAuthStore>,
) -> Result<zen_agent_app::ZenAgentApp> {
    let database_path = unique_workspace("mcp-oauth-preflight-db")?.with_extension("sqlite");
    let database_url = format!("sqlite://{}", database_path.display());
    let sqlite_store = Arc::new(
        SqliteRuntimeStateStore::connect_v0200_fenced(
            &database_path,
            zen_agent_domain::ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
        )
        .await?,
    );
    sqlite_store
        .upsert_trust_policy(http_mcp_trust_policy_for_test(
            "00000000-0000-0000-0000-000000000736",
            "mcp.docs_http",
        )?)
        .await?;

    RuntimeBuilder::sqlite_defaults()
        .with_database_url(database_url)
        .with_sqlite_runtime_state_store(sqlite_store.as_ref().clone())
        .with_workspace_root(workspace_root)
        .with_mcp_client(mcp_client)
        .with_mcp_operator_store(sqlite_store.clone())
        .with_external_source_trust_policy_store(sqlite_store)
        .with_mcp_operator_config_catalog(McpOperatorConfigCatalogInput {
            configs: vec![oauth_http_operator_config("docs_http", "zen-agent-cli")],
            errors: vec![],
        })
        .with_mcp_oauth_authorization_workflow(workflow)
        .with_mcp_oauth_device_authorization_store(device_store)
        .with_mcp_authorization_store(auth_store)
        .with_mcp_oauth_token_store(token_store)
        .build()
        .await
}

async fn build_pkce_sse_operator_app(
    mcp_client: Arc<CountingMcpClient>,
    workflow: Arc<RecordingOAuthWorkflow>,
    auth_store: Arc<FakeAuthorizationStore>,
    token_store: Arc<FakeTokenStore>,
    public_store: Arc<FakePublicOAuthStore>,
    callback_factory: Arc<FakePkceCallbackFactory>,
    config: McpOperatorConfigInput,
    trust_policies: Vec<zen_agent_domain::ExternalSourceTrustPolicy>,
) -> Result<zen_agent_app::ZenAgentApp> {
    let database_path = unique_workspace("mcp-pkce-sse-db")?.with_extension("sqlite");
    let database_url = format!("sqlite://{}", database_path.display());
    let sqlite_store = Arc::new(
        SqliteRuntimeStateStore::connect_v0200_fenced(
            &database_path,
            zen_agent_domain::ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
        )
        .await?,
    );
    for policy in trust_policies {
        sqlite_store.upsert_trust_policy(policy).await?;
    }

    RuntimeBuilder::sqlite_defaults()
        .with_database_url(database_url)
        .with_sqlite_runtime_state_store(sqlite_store.as_ref().clone())
        .with_workspace_root(unique_workspace("mcp-pkce-sse")?)
        .with_mcp_client(mcp_client)
        .with_mcp_operator_store(sqlite_store.clone())
        .with_external_source_trust_policy_store(sqlite_store)
        .with_mcp_operator_config_catalog(McpOperatorConfigCatalogInput {
            configs: vec![config],
            errors: vec![],
        })
        .with_mcp_oauth_authorization_workflow(workflow)
        .with_mcp_oauth_device_authorization_store(public_store.clone())
        .with_mcp_oauth_pkce_authorization_store(public_store)
        .with_mcp_authorization_store(auth_store)
        .with_mcp_oauth_token_store(token_store)
        .with_mcp_oauth_pkce_callback_listener_factory(callback_factory)
        .build()
        .await
}

fn write_oauth_http_mcp_config(workspace: &std::path::Path) -> Result<()> {
    let mcp_dir = workspace.join(".zen-agent").join("mcp");
    std::fs::create_dir_all(&mcp_dir)?;
    std::fs::write(
        mcp_dir.join("docs-http.toml"),
        r#"
server_id = "docs_http"
display_name = "Docs HTTP"
enabled = true
transport = "http"
endpoint_url = "https://mcp.example.test/rpc"
timeout_secs = 8
connect_timeout_secs = 3
request_timeout_secs = 8
max_response_bytes = 65536
startup_policy = "manual"
allowed_tool_name_prefixes = ["search_"]
allowed_tool_names = ["search_docs_0"]
allowed_resource_uri_prefixes = ["https://mcp.example.test/resources/"]
read_only = true

[oauth]
issuer = "https://issuer.example"
client_id = "zen-agent-cli"
scopes = ["mcp.read"]
audience = "https://mcp.example"
grant_policy = "device_authorization"
"#,
    )?;
    Ok(())
}

fn mcp_static_readiness_evidence(
    readiness: &zen_agent_app::readiness::snapshot::ReadinessSnapshot,
) -> Result<serde_json::Value> {
    let mcp = readiness
        .checks
        .iter()
        .find(|check| check.check_id == "mcp.static_config")
        .expect("mcp readiness");
    Ok(serde_json::from_str(&mcp.evidence_json)?)
}

fn mcp_static_readiness_server<'a>(
    evidence: &'a serde_json::Value,
    server_id: &str,
) -> &'a serde_json::Value {
    evidence["mcp_servers"]
        .as_array()
        .and_then(|servers| {
            servers
                .iter()
                .find(|server| server["server_id"] == server_id)
        })
        .expect("mcp readiness server")
}

#[derive(Debug)]
struct RecordingOAuthWorkflow {
    refresh_calls: AtomicUsize,
    pkce_start_calls: AtomicUsize,
    pkce_exchange_calls: AtomicUsize,
    latest_pkce_state: Mutex<Option<String>>,
    refresh_outcome: McpOAuthRefreshOutcome,
}

impl RecordingOAuthWorkflow {
    fn refresh_success() -> Result<Self> {
        Ok(Self {
            refresh_calls: AtomicUsize::new(0),
            pkce_start_calls: AtomicUsize::new(0),
            pkce_exchange_calls: AtomicUsize::new(0),
            latest_pkce_state: Mutex::new(None),
            refresh_outcome: McpOAuthRefreshOutcome::Refreshed {
                token_material: McpOAuthTokenMaterial::new(
                    "ACCESS_TOKEN_OPERATOR_REFRESHED".to_owned(),
                    Some("REFRESH_TOKEN_OPERATOR_REFRESHED".to_owned()),
                    None,
                )?,
            },
        })
    }

    fn refresh_failure() -> Self {
        Self {
            refresh_calls: AtomicUsize::new(0),
            pkce_start_calls: AtomicUsize::new(0),
            pkce_exchange_calls: AtomicUsize::new(0),
            latest_pkce_state: Mutex::new(None),
            refresh_outcome: McpOAuthRefreshOutcome::Failed {
                reason_code: "mcp.authorization.refresh_failed".to_owned(),
            },
        }
    }

    fn refresh_count(&self) -> usize {
        self.refresh_calls.load(Ordering::SeqCst)
    }

    fn latest_pkce_state(&self) -> Option<String> {
        self.latest_pkce_state
            .lock()
            .expect("pkce state lock")
            .clone()
    }
}

#[async_trait]
impl McpOAuthAuthorizationWorkflowPort for RecordingOAuthWorkflow {
    async fn discover_metadata(
        &self,
        _request: McpOAuthMetadataDiscoveryRequest,
    ) -> Result<McpOAuthMetadata> {
        oauth_metadata()
    }

    async fn start_device_authorization(
        &self,
        request: McpOAuthDeviceAuthorizationStartRequest,
    ) -> Result<McpOAuthDeviceAuthorizationStart> {
        let now = OffsetDateTime::now_utc();
        let job = McpOAuthDeviceAuthorizationJob::new_pending(
            McpOAuthDeviceAuthorizationJobId::new("operator-refresh-job")?,
            request.workspace_id,
            request.server_id,
            request.binding,
            "https://issuer.example/device".to_owned(),
            now + time::Duration::minutes(10),
            5,
            Some("mcp.authorization.device_pending".to_owned()),
            now,
        )?;
        Ok(McpOAuthDeviceAuthorizationStart {
            job,
            verification_uri: "https://issuer.example/device".to_owned(),
            user_code: "OPERATOR-CODE".to_owned(),
            poll_interval_secs: 5,
        })
    }

    async fn poll_device_authorization(
        &self,
        request: McpOAuthDevicePollRequest,
    ) -> Result<McpOAuthDevicePollOutcome> {
        let now = OffsetDateTime::now_utc();
        let binding = McpOAuthTokenBinding::new(zen_agent_domain::McpOAuthTokenBindingInput {
            workspace_id: zen_agent_app::build_bootstrap_workspace(),
            server_id: McpServerId::new("docs_http")?,
            issuer: "https://issuer.example".to_owned(),
            client_id: "zen-agent-cli".to_owned(),
            scopes: vec!["mcp.read".to_owned()],
            audience: Some("https://mcp.example".to_owned()),
            config_digest: "0".repeat(64),
            metadata_digest: "0".repeat(64),
        })?;
        let job = McpOAuthDeviceAuthorizationJob::new_pending(
            request.job_id,
            zen_agent_app::build_bootstrap_workspace(),
            McpServerId::new("docs_http")?,
            binding,
            "https://issuer.example/device".to_owned(),
            now + time::Duration::minutes(10),
            5,
            Some("mcp.authorization.authorized".to_owned()),
            now,
        )?;
        Ok(McpOAuthDevicePollOutcome::Authorized {
            job,
            token_material: McpOAuthTokenMaterial::new(
                "ACCESS_TOKEN_OPERATOR_INITIAL".to_owned(),
                Some("REFRESH_TOKEN_OPERATOR_INITIAL".to_owned()),
                None,
            )?,
        })
    }

    async fn authorization_job_status(
        &self,
        _job_id: &McpOAuthDeviceAuthorizationJobId,
    ) -> Result<Option<McpOAuthDeviceAuthorizationJob>> {
        Ok(None)
    }

    async fn start_pkce_authorization(
        &self,
        request: McpOAuthPkceAuthorizationUrlRequest,
    ) -> Result<McpOAuthPkceAuthorizationUrlStart> {
        self.pkce_start_calls.fetch_add(1, Ordering::SeqCst);
        *self.latest_pkce_state.lock().expect("pkce state lock") = Some(request.state.clone());
        Ok(McpOAuthPkceAuthorizationUrlStart {
            authorization_url: format!(
                "{}?response_type=code&state={}&code_challenge={}",
                request.metadata.authorization_endpoint(),
                request.state,
                request.code_challenge
            ),
            expires_at: OffsetDateTime::now_utc() + time::Duration::minutes(10),
            redaction_marker: "REDACTED".to_owned(),
        })
    }

    async fn exchange_pkce_authorization_code(
        &self,
        request: McpOAuthPkceTokenExchangeRequest,
    ) -> Result<McpOAuthPkceTokenExchangeOutcome> {
        self.pkce_exchange_calls.fetch_add(1, Ordering::SeqCst);
        let rendered = format!("{request:?}");
        assert!(!rendered.contains("PKCE_CODE_M4_SSE_SENTINEL"));
        assert!(!rendered.contains("PKCE_VERIFIER_M4_SSE_SENTINEL"));
        Ok(McpOAuthPkceTokenExchangeOutcome::Authorized {
            token_material: McpOAuthTokenMaterial::new(
                "ACCESS_TOKEN_OPERATOR_INITIAL".to_owned(),
                Some("REFRESH_TOKEN_OPERATOR_INITIAL".to_owned()),
                None,
            )?,
        })
    }

    async fn refresh_authorization(
        &self,
        _request: McpOAuthRefreshRequest,
    ) -> Result<McpOAuthRefreshOutcome> {
        self.refresh_calls.fetch_add(1, Ordering::SeqCst);
        Ok(self.refresh_outcome.clone())
    }

    async fn revoke_authorization(
        &self,
        _request: McpOAuthRevokeRequest,
    ) -> Result<McpOAuthRevokeOutcome> {
        Ok(McpOAuthRevokeOutcome::NotSupported)
    }
}

#[derive(Default)]
struct FakePublicOAuthStore {
    metadata: Mutex<Vec<McpOAuthMetadataRecord>>,
    jobs: Mutex<Vec<McpOAuthDeviceAuthorizationJob>>,
    pkce_jobs: Mutex<Vec<McpOAuthPkceAuthorizationJob>>,
}

impl FakePublicOAuthStore {
    fn latest_job_id(&self) -> Option<McpOAuthDeviceAuthorizationJobId> {
        self.jobs
            .lock()
            .expect("job lock")
            .last()
            .map(|job| job.job_id.clone())
    }

    fn latest_pkce_state(&self) -> Option<McpOAuthPkceAuthorizationJobState> {
        self.pkce_jobs
            .lock()
            .expect("pkce job lock")
            .last()
            .map(|job| job.state)
    }
}

#[async_trait]
impl McpOAuthDeviceAuthorizationStorePort for FakePublicOAuthStore {
    async fn upsert_oauth_metadata(&self, record: McpOAuthMetadataRecord) -> Result<()> {
        self.metadata.lock().expect("metadata lock").push(record);
        Ok(())
    }

    async fn current_oauth_metadata(
        &self,
        _query: &McpOAuthMetadataQuery,
    ) -> Result<Option<McpOAuthMetadataRecord>> {
        Ok(self.metadata.lock().expect("metadata lock").last().cloned())
    }

    async fn current_oauth_metadata_for_server(
        &self,
        _workspace_id: &WorkspaceId,
        _server_id: &McpServerId,
        _config_digest: &str,
    ) -> Result<Option<McpOAuthMetadataRecord>> {
        Ok(self.metadata.lock().expect("metadata lock").last().cloned())
    }

    async fn upsert_device_authorization_job(
        &self,
        job: McpOAuthDeviceAuthorizationJob,
    ) -> Result<()> {
        self.jobs.lock().expect("job lock").push(job);
        Ok(())
    }

    async fn current_device_authorization_job(
        &self,
        workspace_id: &WorkspaceId,
        server_id: &McpServerId,
    ) -> Result<Option<McpOAuthDeviceAuthorizationJob>> {
        Ok(self
            .jobs
            .lock()
            .expect("job lock")
            .iter()
            .rev()
            .find(|job| {
                job.workspace_id == *workspace_id
                    && job.server_id == *server_id
                    && matches!(
                        job.state,
                        McpOAuthDeviceAuthorizationJobState::Pending
                            | McpOAuthDeviceAuthorizationJobState::SlowDown
                    )
            })
            .cloned())
    }

    async fn device_authorization_job_by_id(
        &self,
        job_id: &McpOAuthDeviceAuthorizationJobId,
    ) -> Result<Option<McpOAuthDeviceAuthorizationJob>> {
        Ok(self
            .jobs
            .lock()
            .expect("job lock")
            .iter()
            .find(|job| &job.job_id == job_id)
            .cloned())
    }

    async fn mark_device_authorization_job_state(
        &self,
        job_id: &McpOAuthDeviceAuthorizationJobId,
        state: McpOAuthDeviceAuthorizationJobState,
        reason_code: Option<String>,
        poll_interval_secs: Option<u64>,
        updated_at: OffsetDateTime,
    ) -> Result<()> {
        if let Some(job) = self
            .jobs
            .lock()
            .expect("job lock")
            .iter_mut()
            .find(|job| &job.job_id == job_id)
        {
            *job = job
                .clone()
                .with_state(state, reason_code, poll_interval_secs, updated_at)?;
        }
        Ok(())
    }
}

#[async_trait]
impl McpOAuthPkceAuthorizationStorePort for FakePublicOAuthStore {
    async fn upsert_pkce_authorization_job(&self, job: McpOAuthPkceAuthorizationJob) -> Result<()> {
        self.pkce_jobs.lock().expect("pkce job lock").push(job);
        Ok(())
    }

    async fn current_pkce_authorization_job(
        &self,
        workspace_id: &WorkspaceId,
        server_id: &McpServerId,
    ) -> Result<Option<McpOAuthPkceAuthorizationJob>> {
        Ok(self
            .pkce_jobs
            .lock()
            .expect("pkce job lock")
            .iter()
            .rev()
            .find(|job| job.workspace_id == *workspace_id && job.server_id == *server_id)
            .cloned())
    }

    async fn mark_pkce_authorization_job_state(
        &self,
        job_id: &McpOAuthPkceAuthorizationJobId,
        state: McpOAuthPkceAuthorizationJobState,
        reason_code: Option<String>,
        updated_at: OffsetDateTime,
    ) -> Result<()> {
        if let Some(job) = self
            .pkce_jobs
            .lock()
            .expect("pkce job lock")
            .iter_mut()
            .find(|job| &job.job_id == job_id)
        {
            *job = job.clone().with_state(state, reason_code, updated_at);
        }
        Ok(())
    }
}

#[derive(Default)]
struct FakeAuthorizationStore {
    records: Mutex<Vec<McpOAuthAuthorizationRecord>>,
}

impl FakeAuthorizationStore {
    fn latest_state(&self) -> Option<McpAuthorizationState> {
        self.records
            .lock()
            .expect("auth lock")
            .last()
            .map(|record| record.state)
    }

    fn mark_latest_for_test(&self, state: McpAuthorizationState, reason_code: Option<String>) {
        if let Some(record) = self.records.lock().expect("auth lock").last_mut() {
            record.state = state;
            record.reason_code = reason_code;
        }
    }
}

#[async_trait]
impl McpAuthorizationStorePort for FakeAuthorizationStore {
    async fn upsert_authorization(&self, record: McpOAuthAuthorizationRecord) -> Result<()> {
        self.records.lock().expect("auth lock").push(record);
        Ok(())
    }

    async fn current_authorization(
        &self,
        binding: &McpOAuthTokenBinding,
    ) -> Result<Option<McpOAuthAuthorizationRecord>> {
        Ok(self
            .records
            .lock()
            .expect("auth lock")
            .iter()
            .rev()
            .find(|record| record.binding.matches(binding))
            .cloned())
    }

    async fn mark_authorization_state(
        &self,
        _binding: &McpOAuthTokenBinding,
        _state: McpAuthorizationState,
        _reason_code: Option<String>,
        _updated_at: OffsetDateTime,
    ) -> Result<()> {
        Ok(())
    }
}

#[derive(Default)]
struct FakeTokenStore {
    tokens: Mutex<Vec<(McpOAuthTokenBinding, McpOAuthTokenMaterial)>>,
}

impl FakeTokenStore {
    fn latest_access_token_secret(&self) -> Option<String> {
        self.tokens
            .lock()
            .expect("token lock")
            .last()
            .map(|(_, material)| material.access_token().to_owned())
    }
}

#[async_trait]
impl McpOAuthTokenStorePort for FakeTokenStore {
    async fn store_tokens(
        &self,
        binding: &McpOAuthTokenBinding,
        material: McpOAuthTokenMaterial,
    ) -> Result<()> {
        self.tokens
            .lock()
            .expect("token lock")
            .push((binding.clone(), material));
        Ok(())
    }

    async fn resolve_access_token(
        &self,
        binding: &McpOAuthTokenBinding,
    ) -> Result<Option<McpOAuthAccessToken>> {
        Ok(self
            .tokens
            .lock()
            .expect("token lock")
            .iter()
            .rev()
            .find(|(candidate, _)| candidate.matches(binding))
            .map(|(_, material)| McpOAuthAccessToken::new(material.access_token().to_owned())))
    }

    async fn take_refresh_token_for_authorization(
        &self,
        binding: &McpOAuthTokenBinding,
    ) -> Result<Option<McpOAuthRefreshToken>> {
        Ok(self
            .tokens
            .lock()
            .expect("token lock")
            .iter()
            .rev()
            .find(|(candidate, _)| candidate.matches(binding))
            .and_then(|(_, material)| material.refresh_token())
            .map(|value| McpOAuthRefreshToken::new(value.to_owned())))
    }

    async fn delete_tokens(&self, binding: &McpOAuthTokenBinding) -> Result<()> {
        self.tokens
            .lock()
            .expect("token lock")
            .retain(|(candidate, _)| !candidate.matches(binding));
        Ok(())
    }
}

#[derive(Default)]
struct FakePkceCallbackFactory {
    callback: Arc<Mutex<Option<McpOAuthPkceCallback>>>,
}

impl FakePkceCallbackFactory {
    fn new() -> Self {
        Self {
            callback: Arc::new(Mutex::new(None)),
        }
    }

    fn set_callback(&self, callback: McpOAuthPkceCallback) {
        *self.callback.lock().expect("pkce callback lock") = Some(callback);
    }
}

#[async_trait]
impl McpOAuthPkceCallbackListenerFactoryPort for FakePkceCallbackFactory {
    async fn bind_random_loopback(&self) -> Result<Arc<dyn McpOAuthPkceCallbackSessionPort>> {
        Ok(Arc::new(FakePkceCallbackSession {
            callback: self.callback.clone(),
        }))
    }
}

struct FakePkceCallbackSession {
    callback: Arc<Mutex<Option<McpOAuthPkceCallback>>>,
}

#[async_trait]
impl McpOAuthPkceCallbackSessionPort for FakePkceCallbackSession {
    fn redirect_uri(&self) -> &str {
        "http://127.0.0.1:51236/callback"
    }

    fn callback_address(&self) -> &str {
        "127.0.0.1:51236"
    }

    async fn wait_for_callback(
        &self,
        _timeout: std::time::Duration,
    ) -> Result<McpOAuthPkceCallback> {
        self.callback
            .lock()
            .expect("pkce callback lock")
            .take()
            .ok_or_else(|| anyhow!("mcp.authorization.job_replayed"))
    }
}

fn oauth_metadata() -> Result<McpOAuthMetadata> {
    McpOAuthMetadata::new(McpOAuthMetadataInput {
        issuer: "https://issuer.example".to_owned(),
        authorization_endpoint: "https://issuer.example/authorize".to_owned(),
        device_authorization_endpoint: "https://issuer.example/device".to_owned(),
        token_endpoint: "https://issuer.example/token".to_owned(),
        revocation_endpoint: Some("https://issuer.example/revoke".to_owned()),
    })
}

fn unique_workspace(prefix: &str) -> Result<std::path::PathBuf> {
    Ok(std::env::temp_dir().join(format!("{prefix}-{}", uuid::Uuid::new_v4())))
}

fn pilot_config(server_id: &str, tool_name: &str) -> McpOperatorConfigInput {
    McpOperatorConfigInput {
        server_id: server_id.to_owned(),
        display_name: server_id.to_owned(),
        enabled: true,
        transport: "stdio".to_owned(),
        command: Some("fixture-mcp".to_owned()),
        runtime_kind: None,
        script_entrypoint: None,
        runtime_resolution: None,
        endpoint_url: None,
        args: vec![],
        working_dir: None,
        env_keys: vec![],
        credential_ref: Some(format!("credential.mcp.{server_id}")),
        header_ref_names: vec![],
        credential_env_keys: vec![format!("{}_API_KEY", server_id.to_ascii_uppercase())],
        timeout_secs: 5,
        connect_timeout_secs: 2,
        request_timeout_secs: 2,
        tool_execution_timeout_secs: 30,
        max_response_bytes: 32,
        allow_localhost: false,
        startup_policy: "manual".to_owned(),
        allowed_tool_name_prefixes: vec![server_id.to_owned()],
        allowed_tool_names: vec![tool_name.to_owned()],
        allowed_resource_uri_prefixes: vec![],
        read_only: true,
        operator_attest_read_only: false,
        trust_state: None,
        oauth_registration: None,
        ..Default::default()
    }
}

fn oauth_http_operator_config(server_id: &str, client_id: &str) -> McpOperatorConfigInput {
    McpOperatorConfigInput {
        server_id: server_id.to_owned(),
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
        credential_ref: None,
        header_ref_names: vec![],
        credential_env_keys: vec![],
        timeout_secs: 8,
        connect_timeout_secs: 3,
        request_timeout_secs: 8,
        tool_execution_timeout_secs: 30,
        max_response_bytes: 65536,
        allow_localhost: false,
        startup_policy: "manual".to_owned(),
        allowed_tool_name_prefixes: vec!["search_".to_owned()],
        allowed_tool_names: vec!["search_docs_0".to_owned()],
        allowed_resource_uri_prefixes: vec!["https://mcp.example.test/resources/".to_owned()],
        read_only: true,
        operator_attest_read_only: false,
        trust_state: None,
        oauth_registration: Some(zen_agent_app::McpOperatorOAuthRegistrationSummary {
            issuer: "https://issuer.example".to_owned(),
            client_id: client_id.to_owned(),
            scopes: vec!["mcp.read".to_owned()],
            audience: Some("https://mcp.example".to_owned()),
            resource: None,
            grant_policy: "device_authorization".to_owned(),
        }),
        ..Default::default()
    }
}

fn sse_operator_config(server_id: &str, allowed_tool_names: Vec<String>) -> McpOperatorConfigInput {
    McpOperatorConfigInput {
        server_id: server_id.to_owned(),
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
        connect_timeout_secs: 3,
        request_timeout_secs: 8,
        tool_execution_timeout_secs: 30,
        max_response_bytes: 65536,
        allow_localhost: false,
        startup_policy: "manual".to_owned(),
        allowed_tool_name_prefixes: vec!["search_".to_owned()],
        allowed_tool_names,
        allowed_resource_uri_prefixes: vec!["https://mcp.example.test/resources/".to_owned()],
        read_only: true,
        operator_attest_read_only: false,
        trust_state: None,
        oauth_registration: None,
        ..Default::default()
    }
}

fn sse_pkce_operator_config(allowed_tool_names: Vec<String>) -> McpOperatorConfigInput {
    McpOperatorConfigInput {
        oauth_registration: Some(zen_agent_app::McpOperatorOAuthRegistrationSummary {
            issuer: "https://issuer.example".to_owned(),
            client_id: "zen-agent-cli".to_owned(),
            scopes: vec!["mcp.read".to_owned()],
            audience: Some("https://mcp.example".to_owned()),
            resource: None,
            grant_policy: "authorization_code_pkce".to_owned(),
        }),
        ..sse_operator_config("docs_sse", allowed_tool_names)
    }
}

fn pilot_tool(name: &str) -> McpToolDescriptor {
    McpToolDescriptor {
        name: name.to_owned(),
        description: "Offline pilot web search".to_owned(),
        input_schema_json: serde_json::json!({
            "type": "object",
            "required": ["query"],
            "properties": { "query": { "type": "string" } }
        })
        .to_string(),
        read_only: true,
        read_only_hint: None,
    }
}

fn pilot_output(raw_tool_name: &str) -> FakeMcpToolOutput {
    FakeMcpToolOutput {
        raw_tool_name: raw_tool_name.to_owned(),
        output_json: serde_json::json!({
            "result": "offline pilot result ".repeat(5_000)
        })
        .to_string(),
    }
}

#[tokio::test]
async fn daily_skill_admission_tracks_current_mcp_tool_visibility() -> Result<()> {
    use zen_agent_app::{PrepareSkillUseRequest, SessionSkillOperatorSource, SkillUseOutcome};
    let temp = tempfile::tempdir()?;
    let package = temp.path().join("skills/docs");
    std::fs::create_dir_all(&package)?;
    std::fs::write(package.join("SKILL.md"), "---\nname: skill.docs\ndescription: MCP dependency fixture\nversion: 1.0.0\ncategory: test\nrequires_tools: [mcp.docs_http.search_docs_0]\n---\nUse the current docs tool.\n")?;
    let db_path = temp.path().join("runtime.sqlite");
    let db = format!("sqlite://{}", db_path.display());
    let store = Arc::new(
        SqliteRuntimeStateStore::connect_v0200_fenced(
            &db_path,
            zen_agent_domain::ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
        )
        .await?,
    );
    store
        .upsert_trust_policy(http_mcp_trust_policy_for_test(
            "00000000-0000-0000-0000-000000000736",
            "mcp.docs_http",
        )?)
        .await?;
    let mcp = CountingMcpClient::ready("docs_http");
    let mut config = oauth_http_operator_config("docs_http", "fixture");
    config.oauth_registration = None;
    let catalog = zen_agent_adapters::FilesystemSkillCatalog::new(
        temp.path().join("profile"),
        temp.path().join("skills"),
    );
    let app = RuntimeBuilder::sqlite_defaults()
        .with_database_url(db)
        .with_sqlite_runtime_state_store(store.as_ref().clone())
        .with_workspace_root(temp.path().to_path_buf())
        .with_skill_daily_use_ui_enabled(true)
        .with_mcp_client(mcp.clone())
        .with_mcp_operator_store(store.clone())
        .with_external_source_trust_policy_store(store)
        .with_mcp_operator_config_catalog(McpOperatorConfigCatalogInput {
            configs: vec![config],
            errors: vec![],
        })
        .build_with_chat_model_and_extension_catalog(zen_agent_adapters::StubChatModel, catalog)
        .await?;
    let session = app.session().start_session().await?;
    let request = PrepareSkillUseRequest {
        session_id: session.session_id.clone(),
        skill_name: "skill.docs".into(),
        operator_source: SessionSkillOperatorSource::Api,
    };
    assert_eq!(
        app.prepare_skill_use_for_test(request.clone())
            .await?
            .outcome,
        SkillUseOutcome::SetupRequired
    );
    app.diagnostics()
        .check_mcp_server_for_operator("docs_http")
        .await?;
    assert!(app
        .list_visible_tools_for_model()
        .await?
        .iter()
        .any(|tool| tool.name == "mcp.docs_http.search_docs_0"));
    let checks = mcp.initialize_count();
    let review = app.prepare_skill_use_for_test(request.clone()).await?;
    assert_eq!(
        review.outcome,
        SkillUseOutcome::ConfirmationRequired,
        "skill admission must see the same current tools as the model"
    );
    assert!(review.missing_requirement_names.is_empty());
    assert_eq!(
        mcp.initialize_count(),
        checks,
        "readiness must read the snapshot without reconnecting"
    );
    assert_eq!(
        mcp.invoke_count(),
        0,
        "skill prepare must not execute MCP tools"
    );
    app.extensions()
        .disable_mcp_server_for_operator("docs_http".into(), None)
        .await?;
    assert!(!app
        .list_visible_tools_for_model()
        .await?
        .iter()
        .any(|tool| tool.name == "mcp.docs_http.search_docs_0"));
    assert_eq!(
        app.prepare_skill_use_for_test(request).await?.outcome,
        SkillUseOutcome::SetupRequired
    );
    let confirmation = app
        .confirm_skill_use_for_test(zen_agent_app::ConfirmSkillUseRequest {
            session_id: review.session_id.clone(),
            skill_name: review.skill_name.clone(),
            proposal_id: review.proposal_id.unwrap(),
            expected_revision: review.expected_revision,
            operator_source: SessionSkillOperatorSource::Api,
        })
        .await?;
    assert!(!matches!(
        confirmation.outcome,
        SkillUseOutcome::Attached | SkillUseOutcome::AlreadyAttached
    ));
    assert_eq!(confirmation.state.revision(), 0);
    assert!(
        confirmation.state.active().is_empty(),
        "old MCP readiness cannot authorize an attachment after disable"
    );
    assert_eq!(mcp.invoke_count(), 0);
    Ok(())
}

#[tokio::test]
async fn mcp_inspect_and_check_reflect_persisted_trust_policy_state() -> Result<()> {
    let mcp_client = CountingMcpClient::ready("docs_http");
    let catalog = McpOperatorConfigCatalogInput {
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
            allowed_tool_names: vec!["search_docs_0".to_owned()],
            allowed_resource_uri_prefixes: vec!["https://mcp.example.test/resources/".to_owned()],
            read_only: true,
            operator_attest_read_only: false,
            trust_state: None,
            oauth_registration: None,
            ..Default::default()
        }],
        errors: vec![],
    };
    let (service, store) = RuntimeTestBuilder::sqlite()
        .with_workspace_root(unique_workspace("mcp-trust-policy-projection")?)
        .build_mcp_operator_with_config_and_store(mcp_client.clone(), catalog, vec![])
        .await?;

    store
        .upsert_trust_policy(http_mcp_trust_policy_for_test(
            "00000000-0000-0000-0000-000000000731",
            "mcp.docs_http",
        )?)
        .await?;

    let snapshot = service
        .extensions()
        .inspect_mcp_server_for_operator("docs_http".to_owned())
        .await?;
    assert_eq!(snapshot.trust_state.as_deref(), Some("trusted"));

    let listed = service.extensions().list_mcp_servers_for_operator().await?;
    let listed = listed
        .iter()
        .find(|snapshot| snapshot.server_id == "docs_http")
        .expect("listed docs_http");
    assert_eq!(listed.trust_state.as_deref(), Some("trusted"));

    let evidence = service
        .diagnostics()
        .check_mcp_server_for_operator("docs_http")
        .await?;
    assert_eq!(evidence.trust_state.as_deref(), Some("trusted"));
    assert_eq!(evidence.runtime_state, "ready");
    Ok(())
}

#[tokio::test]
async fn approved_stdio_session_records_sanitized_catalog_digest() -> Result<()> {
    let service = RuntimeTestBuilder::sqlite()
        .with_workspace_root(unique_workspace("mcp-stdio-catalog-digest")?)
        .build_mcp_operator()
        .await?;

    let evidence = service
        .diagnostics()
        .check_mcp_server_for_operator("docs")
        .await?;
    assert_eq!(evidence.runtime_state, "blocked");
    assert_eq!(evidence.reason_code, "mcp.stdio_session_context_required");

    let inspected_before = service
        .extensions()
        .inspect_mcp_server_for_operator("docs".to_owned())
        .await?;
    assert!(inspected_before.catalog_digest.is_empty());

    service
        .extensions()
        .record_approved_stdio_catalog_snapshot_for_test(
            "docs".to_owned(),
            vec![McpToolDescriptor {
                name: "search_docs".to_owned(),
                description: "Search docs".to_owned(),
                input_schema_json: r#"{"type":"object"}"#.to_owned(),
                read_only: true,
                read_only_hint: None,
            }],
        )
        .await?;

    let inspected = service
        .extensions()
        .inspect_mcp_server_for_operator("docs".to_owned())
        .await?;
    assert!(inspected.catalog_digest.starts_with("sha256:"));
    assert_eq!(inspected.catalog_digest.len(), "sha256:".len() + 64);
    let listed = service.extensions().list_mcp_servers_for_operator().await?;
    let listed_docs = listed
        .iter()
        .find(|server| server.server_id == "docs")
        .expect("docs server");
    assert_eq!(listed_docs.catalog_digest, inspected.catalog_digest);

    let evidence_after = service
        .diagnostics()
        .check_mcp_server_for_operator("docs")
        .await?;
    assert_eq!(evidence_after.reason_code, "mcp.stdio_session_context_required");
    Ok(())
}

fn create_linux_write_bundle(
    workspace: &std::path::Path,
    relative_dir: &str,
) -> Result<String> {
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

fn write_stdio_operator_config(server_id: &str, command: &str) -> McpOperatorConfigInput {
    McpOperatorConfigInput {
        server_id: server_id.to_owned(),
        display_name: "Workspace Doc Writer".to_owned(),
        enabled: true,
        transport: "stdio".to_owned(),
        command: Some(command.to_owned()),
        runtime_kind: None,
        script_entrypoint: None,
        runtime_resolution: None,
        endpoint_url: None,
        args: vec!["--stdio".to_owned()],
        working_dir: None,
        env_keys: vec![],
        credential_ref: None,
        header_ref_names: vec![],
        credential_env_keys: vec![],
        timeout_secs: 5,
        connect_timeout_secs: 2,
        request_timeout_secs: 2,
        tool_execution_timeout_secs: 30,
        max_response_bytes: 65_536,
        allow_localhost: false,
        allow_insecure_http: false,
        startup_policy: "manual".to_owned(),
        allowed_tool_name_prefixes: vec![],
        allowed_tool_names: vec!["read_doc".to_owned(), "write_doc".to_owned()],
        allowed_mutation_tools: vec!["write_doc".to_owned()],
        mutation_risk_class: Some("write_workspace".to_owned()),
        mutation_scope: Some("docs/out".to_owned()),
        mutation_grant_ttl_secs: 86_400,
        mutation_max_input_bytes: 65_536,
        mutation_max_output_bytes: 65_536,
        allowed_resource_uri_prefixes: vec![],
        read_only: false,
        operator_attest_read_only: false,
        trust_state: None,
        oauth_registration: None,
    }
}

fn write_stdio_trust_policy(server_id: &str) -> Result<ExternalSourceTrustPolicy> {
    stdio_mcp_trust_policy_for_test(
        "00000000-0000-0000-0000-000000000750",
        &format!("mcp.{server_id}"),
    )
}

fn single_config_catalog(config: McpOperatorConfigInput) -> McpOperatorConfigCatalogInput {
    McpOperatorConfigCatalogInput {
        configs: vec![config],
        errors: vec![],
    }
}

async fn build_write_operator_app_with_store(
    store: &SqliteRuntimeStateStore,
    database_url: String,
    workspace_root: std::path::PathBuf,
    catalog: McpOperatorConfigCatalogInput,
    team_enforced: bool,
    mcp_client: Arc<dyn McpClientPort>,
) -> Result<zen_agent_app::ZenAgentApp> {
    let mut builder = RuntimeBuilder::sqlite_defaults()
        .with_database_url(database_url)
        .with_sqlite_runtime_state_store(store.clone())
        .with_workspace_root(workspace_root)
        .with_mcp_client(mcp_client)
        .with_external_source_trust_policy_store(Arc::new(store.clone()))
        .with_mcp_operator_store(Arc::new(store.clone()))
        .with_mcp_tool_grant_store(Arc::new(store.clone()))
        .with_mcp_operator_config_catalog(catalog)
        .with_team_enforced(team_enforced);
    if team_enforced {
        let policy_path = std::env::temp_dir().join(format!(
            "zen-agent-team-risk-policy-{}.toml",
            uuid::Uuid::new_v4()
        ));
        std::fs::write(
            &policy_path,
            "schema_revision = 1\n\n[risk]\nread_workspace = \"allow\"\nwrite_workspace = \"allow\"\nexecute_process = \"approve_session\"\nexternal_mutation = \"approve_once\"\nsensitive_shared = \"approve_maintainer\"\n",
        )?;
        builder = builder.with_team_risk_policy_path(policy_path);
    }
    builder.build().await
}

async fn build_write_operator_app(
    workspace_root: std::path::PathBuf,
    catalog: McpOperatorConfigCatalogInput,
    policies: Vec<ExternalSourceTrustPolicy>,
    team_enforced: bool,
    mcp_client: Arc<dyn McpClientPort>,
) -> Result<(zen_agent_app::ZenAgentApp, SqliteRuntimeStateStore, String)> {
    let database_path = std::env::temp_dir().join(format!(
        "zen-agent-mcp-write-{}.sqlite3",
        uuid::Uuid::new_v4()
    ));
    let database_url = format!(
        "sqlite://{}",
        database_path.to_string_lossy().replace('\\', "/")
    );
    let store = SqliteRuntimeStateStore::connect_v0200_fenced(
        &database_path,
        zen_agent_domain::ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
    )
    .await?;
    for policy in policies {
        store.upsert_trust_policy(policy).await?;
    }
    let app = build_write_operator_app_with_store(
        &store,
        database_url.clone(),
        workspace_root,
        catalog,
        team_enforced,
        mcp_client,
    )
    .await?;
    Ok((app, store, database_url))
}

async fn seed_stale_write_grant(
    store: &SqliteRuntimeStateStore,
    server_id: &str,
) -> Result<McpToolGrant> {
    let grant = McpToolGrant::mutation(
        McpServerId::new(server_id)?,
        format!("mcp.{server_id}.write_doc"),
        McpToolRiskClass::WriteWorkspace,
        Some("docker-stdio-write-workspace-v1".to_owned()),
        "docs/out",
        "none",
        65_536,
        65_536,
        "once_or_session",
        Some("2030-01-01T00:00:00Z".to_owned()),
        "v0.32.0-mcp-stdio-write",
    )?;
    store.upsert_mcp_tool_grant(grant.clone()).await?;
    Ok(grant)
}

#[tokio::test]
async fn stdio_write_check_rejects_bundle_larger_than_docker_snapshot_budget() -> Result<()> {
    let workspace = unique_workspace("mcp-stdio-write-oversize")?;
    let command = create_linux_write_bundle(&workspace, "bundles/doc-writer")?;
    let executable = workspace.join(&command);
    let mut bytes = std::fs::read(&executable)?;
    bytes.resize(1_048_577, 0);
    std::fs::write(&executable, &bytes)?;
    let manifest = executable.with_file_name("manifest.json");
    let mut metadata: serde_json::Value = serde_json::from_slice(&std::fs::read(&manifest)?)?;
    metadata["entry_sha256"] = json!(format!("sha256:{:x}", Sha256::digest(&bytes)));
    std::fs::write(manifest, serde_json::to_vec(&metadata)?)?;
    let config = write_stdio_operator_config("doc_writer", &command);
    let (app, store, _) = build_write_operator_app(
        workspace,
        single_config_catalog(config),
        vec![write_stdio_trust_policy("doc_writer")?],
        false,
        CountingMcpClient::ready("doc_writer"),
    )
    .await?;
    let evidence = app.diagnostics().check_mcp_server_for_operator("doc_writer").await?;
    assert_eq!(evidence.reason_code, "mcp.stdio.snapshot_too_large");
    assert!(store.list_mcp_tool_grants_for_server(&McpServerId::new("doc_writer")?).await?.is_empty());
    Ok(())
}

#[tokio::test]
async fn stdio_write_check_materializes_grant_without_spawning_and_records_ready_evidence(
) -> Result<()> {
    let workspace = unique_workspace("mcp-stdio-write-ready")?;
    let command = create_linux_write_bundle(&workspace, "bundles/doc-writer")?;
    let config = write_stdio_operator_config("doc_writer", &command);
    let client = CountingMcpClient::ready("doc_writer");
    let (app, store, _) = build_write_operator_app(
        workspace,
        single_config_catalog(config),
        vec![write_stdio_trust_policy("doc_writer")?],
        false,
        client.clone(),
    )
    .await?;

    let evidence = app
        .diagnostics()
        .check_mcp_server_for_operator("doc_writer")
        .await?;
    assert_eq!(client.initialize_count(), 0);
    assert_eq!(evidence.runtime_state, "blocked");
    assert_eq!(evidence.reason_code, "mcp.stdio_session_context_required");
    assert_eq!(evidence.startup_result, "session_context_required");
    assert_eq!(evidence.grant_status.as_deref(), Some("ready"));
    assert_eq!(evidence.active_mutation_grant_count, 1);
    assert_eq!(evidence.mutation_scope.as_deref(), Some("docs/out"));

    let server_id = McpServerId::new("doc_writer")?;
    let grants = store.list_mcp_tool_grants_for_server(&server_id).await?;
    assert_eq!(grants.len(), 1);
    let grant = &grants[0];
    assert_eq!(grant.normalized_tool_name(), "mcp.doc_writer.write_doc");
    assert_eq!(grant.risk_class(), McpToolRiskClass::WriteWorkspace);
    assert_eq!(
        grant.sandbox_profile(),
        Some("docker-stdio-write-workspace-v1")
    );
    assert_eq!(grant.workspace_scope(), Some("docs/out"));
    assert_eq!(grant.network_scope(), Some("none"));
    assert_eq!(grant.max_input_bytes(), Some(65_536));
    assert_eq!(grant.max_output_bytes(), Some(65_536));
    assert_eq!(grant.approval_mode(), Some("once_or_session"));
    assert_eq!(grant.policy_revision(), Some("v0.32.0-mcp-stdio-write"));
    assert!(grant.expires_at().is_some());

    let inspected = app
        .extensions()
        .inspect_mcp_server_for_operator("doc_writer".into())
        .await?;
    assert_eq!(grant.config_digest(), Some(inspected.config_digest.as_str()));
    assert_eq!(inspected.grant_status.as_deref(), Some("ready"));
    assert_eq!(inspected.active_mutation_grant_count, 1);
    assert_eq!(inspected.mutation_scope.as_deref(), Some("docs/out"));
    assert!(inspected.descriptor_hint_conflicts.is_empty());
    let latest_check = inspected.latest_check.as_ref().expect("latest check");
    assert_eq!(latest_check.grant_status.as_deref(), Some("ready"));
    assert_eq!(latest_check.active_mutation_grant_count, 1);
    assert_eq!(latest_check.mutation_scope.as_deref(), Some("docs/out"));
    let exposed = app
        .list_mcp_tool_grants_for_server("doc_writer")
        .await?;
    assert_eq!(exposed, grants);
    let exposed_via_extensions = app
        .extensions()
        .list_mcp_tool_grants_for_server("doc_writer".to_owned())
        .await?;
    assert_eq!(exposed_via_extensions, grants);
    Ok(())
}

#[tokio::test]
async fn disabled_stdio_writer_suggests_enable_even_after_check() -> Result<()> {
    let workspace = unique_workspace("mcp-disabled-writer")?;
    let command = create_linux_write_bundle(&workspace, "bundles/doc-writer")?;
    let (app, _, _) = build_write_operator_app(
        workspace,
        single_config_catalog(write_stdio_operator_config("doc_writer", &command)),
        vec![write_stdio_trust_policy("doc_writer")?],
        false,
        CountingMcpClient::ready("doc_writer"),
    )
    .await?;
    let extensions = app.extensions();
    extensions
        .disable_mcp_server_for_operator("doc_writer".into(), None)
        .await?;
    app.diagnostics()
        .check_mcp_server_for_operator("doc_writer")
        .await?;
    let disabled = extensions
        .inspect_mcp_server_for_operator("doc_writer".into())
        .await?;
    assert!(!disabled.enabled);
    assert_eq!(disabled.next_action.as_deref(), Some("enable"));
    let enabled = extensions
        .enable_mcp_server_for_operator("doc_writer".into())
        .await?;
    assert_eq!(enabled.next_action.as_deref(), Some("check"));
    Ok(())
}

#[tokio::test]
async fn stdio_write_check_blocks_team_edition_and_purges_stale_grants() -> Result<()> {
    let workspace = unique_workspace("mcp-stdio-write-team")?;
    let command = create_linux_write_bundle(&workspace, "bundles/doc-writer")?;
    let config = write_stdio_operator_config("doc_writer", &command);
    let client = CountingMcpClient::ready("doc_writer");
    let (app, store, _) = build_write_operator_app(
        workspace,
        single_config_catalog(config),
        vec![write_stdio_trust_policy("doc_writer")?],
        true,
        client.clone(),
    )
    .await?;
    seed_stale_write_grant(&store, "doc_writer").await?;

    let evidence = app
        .diagnostics()
        .check_mcp_server_for_operator("doc_writer")
        .await?;
    assert_eq!(client.initialize_count(), 0);
    assert_eq!(evidence.runtime_state, "blocked");
    assert_eq!(
        evidence.reason_code,
        "mcp.mutation.personal_edition_required"
    );
    assert_eq!(evidence.grant_status.as_deref(), Some("blocked_edition"));
    assert_eq!(evidence.active_mutation_grant_count, 0);
    let server_id = McpServerId::new("doc_writer")?;
    assert!(store
        .list_mcp_tool_grants_for_server(&server_id)
        .await?
        .is_empty());
    Ok(())
}

#[tokio::test]
async fn stdio_write_check_blocks_untrusted_and_local_process_denied_and_purges_grants(
) -> Result<()> {
    let workspace = unique_workspace("mcp-stdio-write-trust")?;
    let command = create_linux_write_bundle(&workspace, "bundles/doc-writer")?;
    let config = write_stdio_operator_config("doc_writer", &command);
    let mut denied_policy = write_stdio_trust_policy("doc_writer")?;
    denied_policy.allow_local_process = false;
    let client = CountingMcpClient::ready("doc_writer");
    let (app, store, _) = build_write_operator_app(
        workspace,
        single_config_catalog(config.clone()),
        vec![denied_policy],
        false,
        client.clone(),
    )
    .await?;
    seed_stale_write_grant(&store, "doc_writer").await?;

    let evidence = app
        .diagnostics()
        .check_mcp_server_for_operator("doc_writer")
        .await?;
    assert_eq!(client.initialize_count(), 0);
    assert_eq!(evidence.runtime_state, "blocked");
    assert_eq!(evidence.reason_code, "mcp.trust.local_process_denied");
    assert_eq!(evidence.grant_status.as_deref(), Some("blocked_trust"));
    let server_id = McpServerId::new("doc_writer")?;
    assert!(store
        .list_mcp_tool_grants_for_server(&server_id)
        .await?
        .is_empty());

    let missing_workspace = unique_workspace("mcp-stdio-write-missing-trust")?;
    let missing_command = create_linux_write_bundle(&missing_workspace, "bundles/doc-writer")?;
    let missing_config = write_stdio_operator_config("doc_writer", &missing_command);
    let (missing_app, missing_store, _) = build_write_operator_app(
        missing_workspace,
        single_config_catalog(missing_config),
        vec![],
        false,
        client.clone(),
    )
    .await?;
    seed_stale_write_grant(&missing_store, "doc_writer").await?;
    let missing_evidence = missing_app
        .diagnostics()
        .check_mcp_server_for_operator("doc_writer")
        .await?;
    assert_eq!(missing_evidence.runtime_state, "blocked");
    assert_eq!(missing_evidence.reason_code, "mcp.trust.missing_policy");
    assert_eq!(
        missing_evidence.grant_status.as_deref(),
        Some("blocked_trust")
    );
    assert!(missing_store
        .list_mcp_tool_grants_for_server(&server_id)
        .await?
        .is_empty());
    Ok(())
}

#[tokio::test]
async fn stdio_write_check_rejects_escaping_and_bundle_overlapping_scope_and_purges_grants(
) -> Result<()> {
    let workspace = unique_workspace("mcp-stdio-write-escape")?;
    let command = create_linux_write_bundle(&workspace, "bundles/doc-writer")?;
    let mut escaping_config = write_stdio_operator_config("doc_writer", &command);
    escaping_config.mutation_scope = Some("../outside".to_owned());
    let client = CountingMcpClient::ready("doc_writer");
    let (escaping_app, escaping_store, _) = build_write_operator_app(
        workspace,
        single_config_catalog(escaping_config),
        vec![write_stdio_trust_policy("doc_writer")?],
        false,
        client.clone(),
    )
    .await?;
    seed_stale_write_grant(&escaping_store, "doc_writer").await?;
    let escaping_evidence = escaping_app
        .diagnostics()
        .check_mcp_server_for_operator("doc_writer")
        .await?;
    assert_eq!(escaping_evidence.runtime_state, "blocked");
    assert_eq!(
        escaping_evidence.reason_code,
        "mcp.config.invalid_mutation_scope"
    );
    let server_id = McpServerId::new("doc_writer")?;
    assert!(escaping_store
        .list_mcp_tool_grants_for_server(&server_id)
        .await?
        .is_empty());

    let overlap_workspace = unique_workspace("mcp-stdio-write-overlap")?;
    let overlap_command =
        create_linux_write_bundle(&overlap_workspace, "docs/out/bundle")?;
    let overlap_config = write_stdio_operator_config("doc_writer", &overlap_command);
    let (overlap_app, overlap_store, _) = build_write_operator_app(
        overlap_workspace,
        single_config_catalog(overlap_config),
        vec![write_stdio_trust_policy("doc_writer")?],
        false,
        client,
    )
    .await?;
    seed_stale_write_grant(&overlap_store, "doc_writer").await?;
    let overlap_evidence = overlap_app
        .diagnostics()
        .check_mcp_server_for_operator("doc_writer")
        .await?;
    assert_eq!(overlap_evidence.runtime_state, "blocked");
    assert_eq!(
        overlap_evidence.reason_code,
        "mcp.config.invalid_mutation_scope"
    );
    assert!(overlap_store
        .list_mcp_tool_grants_for_server(&server_id)
        .await?
        .is_empty());
    Ok(())
}

#[tokio::test]
async fn stdio_write_reconciles_removed_tools_readonly_rollback_drift_and_expiry() -> Result<()> {
    let workspace = unique_workspace("mcp-stdio-write-reconcile")?;
    let command = create_linux_write_bundle(&workspace, "bundles/doc-writer")?;
    let mut config = write_stdio_operator_config("doc_writer", &command);
    config.allowed_tool_names = vec![
        "read_doc".to_owned(),
        "write_doc".to_owned(),
        "edit_doc".to_owned(),
    ];
    config.allowed_mutation_tools = vec!["write_doc".to_owned(), "edit_doc".to_owned()];
    let client = CountingMcpClient::ready("doc_writer");
    let (app, store, database_url) = build_write_operator_app(
        workspace.clone(),
        single_config_catalog(config.clone()),
        vec![write_stdio_trust_policy("doc_writer")?],
        false,
        client.clone(),
    )
    .await?;
    let first = app
        .diagnostics()
        .check_mcp_server_for_operator("doc_writer")
        .await?;
    assert_eq!(first.grant_status.as_deref(), Some("ready"));
    assert_eq!(first.active_mutation_grant_count, 2);
    let server_id = McpServerId::new("doc_writer")?;
    assert_eq!(
        store
            .list_mcp_tool_grants_for_server(&server_id)
            .await?
            .len(),
        2
    );
    drop(app);

    let mut reduced = config;
    reduced.allowed_mutation_tools = vec!["write_doc".to_owned()];
    let app = build_write_operator_app_with_store(
        &store,
        database_url.clone(),
        workspace.clone(),
        single_config_catalog(reduced.clone()),
        false,
        client.clone(),
    )
    .await?;
    let stale = app
        .extensions()
        .inspect_mcp_server_for_operator("doc_writer".into())
        .await?;
    assert_eq!(stale.grant_status.as_deref(), Some("stale_config_digest"));
    assert_eq!(stale.active_mutation_grant_count, 0);
    assert_eq!(stale.next_action.as_deref(), Some("check"));

    let second = app
        .diagnostics()
        .check_mcp_server_for_operator("doc_writer")
        .await?;
    assert_eq!(second.grant_status.as_deref(), Some("ready"));
    assert_eq!(second.active_mutation_grant_count, 1);
    let listed = store.list_mcp_tool_grants_for_server(&server_id).await?;
    assert_eq!(
        listed
            .iter()
            .map(McpToolGrant::normalized_tool_name)
            .collect::<Vec<_>>(),
        vec!["mcp.doc_writer.write_doc"]
    );

    let ready = app
        .extensions()
        .inspect_mcp_server_for_operator("doc_writer".into())
        .await?;
    let expired_grant = McpToolGrant::mutation(
        server_id.clone(),
        "mcp.doc_writer.write_doc".to_owned(),
        McpToolRiskClass::WriteWorkspace,
        Some("docker-stdio-write-workspace-v1".to_owned()),
        "docs/out",
        "none",
        65_536,
        65_536,
        "once_or_session",
        Some("2020-01-01T00:00:00Z".to_owned()),
        "v0.32.0-mcp-stdio-write",
    )?
    .with_config_digest(ready.config_digest.clone())?;
    store.upsert_mcp_tool_grant(expired_grant).await?;
    let expired = app
        .extensions()
        .inspect_mcp_server_for_operator("doc_writer".into())
        .await?;
    assert_eq!(expired.grant_status.as_deref(), Some("expired"));
    assert_eq!(expired.active_mutation_grant_count, 0);
    drop(app);

    let mut read_only = reduced;
    read_only.read_only = true;
    read_only.allowed_mutation_tools = vec![];
    read_only.mutation_risk_class = None;
    read_only.mutation_scope = None;
    let app = build_write_operator_app_with_store(
        &store,
        database_url,
        workspace,
        single_config_catalog(read_only),
        false,
        client,
    )
    .await?;
    let rollback = app
        .diagnostics()
        .check_mcp_server_for_operator("doc_writer")
        .await?;
    assert_eq!(rollback.reason_code, "mcp.stdio_session_context_required");
    assert!(store
        .list_mcp_tool_grants_for_server(&server_id)
        .await?
        .is_empty());
    Ok(())
}

#[tokio::test]
async fn stdio_write_inspect_surfaces_descriptor_hint_conflicts_after_catalog_snapshot(
) -> Result<()> {
    let workspace = unique_workspace("mcp-stdio-write-conflicts")?;
    let command = create_linux_write_bundle(&workspace, "bundles/doc-writer")?;
    let config = write_stdio_operator_config("doc_writer", &command);
    let client = CountingMcpClient::ready("doc_writer");
    let (app, _store, _) = build_write_operator_app(
        workspace,
        single_config_catalog(config),
        vec![write_stdio_trust_policy("doc_writer")?],
        false,
        client,
    )
    .await?;
    app.diagnostics()
        .check_mcp_server_for_operator("doc_writer")
        .await?;
    let before = app
        .extensions()
        .inspect_mcp_server_for_operator("doc_writer".into())
        .await?;
    assert!(before.descriptor_hint_conflicts.is_empty());

    app.extensions()
        .record_approved_stdio_catalog_snapshot_for_test(
            "doc_writer".to_owned(),
            vec![
                McpToolDescriptor {
                    name: "read_doc".to_owned(),
                    description: "Read docs".to_owned(),
                    input_schema_json: r#"{"type":"object"}"#.to_owned(),
                    read_only: true,
                    read_only_hint: Some(true),
                },
                McpToolDescriptor {
                    name: "write_doc".to_owned(),
                    description: "Write docs".to_owned(),
                    input_schema_json: r#"{"type":"object"}"#.to_owned(),
                    read_only: false,
                    read_only_hint: Some(true),
                },
            ],
        )
        .await?;
    let after = app
        .extensions()
        .inspect_mcp_server_for_operator("doc_writer".into())
        .await?;
    assert_eq!(
        after.descriptor_hint_conflicts,
        vec!["write_doc".to_owned()]
    );
    assert_eq!(after.grant_status.as_deref(), Some("ready"));
    let latest_check = after.latest_check.as_ref().expect("latest check");
    assert_eq!(
        latest_check.descriptor_hint_conflicts,
        vec!["write_doc".to_owned()]
    );
    Ok(())
}

#[tokio::test]
async fn stdio_write_check_rejects_invalid_runtime_mutation_config_and_purges_grants(
) -> Result<()> {
    let workspace = unique_workspace("mcp-stdio-write-invalid-ttl")?;
    let command = create_linux_write_bundle(&workspace, "bundles/doc-writer")?;
    let mut config = write_stdio_operator_config("doc_writer", &command);
    config.mutation_grant_ttl_secs = 0;
    let client = CountingMcpClient::ready("doc_writer");
    let (app, store, _) = build_write_operator_app(
        workspace,
        single_config_catalog(config),
        vec![write_stdio_trust_policy("doc_writer")?],
        false,
        client.clone(),
    )
    .await?;
    seed_stale_write_grant(&store, "doc_writer").await?;
    let evidence = app
        .diagnostics()
        .check_mcp_server_for_operator("doc_writer")
        .await?;
    assert_eq!(evidence.runtime_state, "blocked");
    assert_eq!(
        evidence.reason_code,
        "mcp.config.invalid_mutation_grant_ttl"
    );
    assert_eq!(evidence.grant_status.as_deref(), Some("missing"));
    let server_id = McpServerId::new("doc_writer")?;
    assert!(store
        .list_mcp_tool_grants_for_server(&server_id)
        .await?
        .is_empty());

    let workspace = unique_workspace("mcp-stdio-write-empty-tools")?;
    let command = create_linux_write_bundle(&workspace, "bundles/doc-writer")?;
    let mut config = write_stdio_operator_config("doc_writer", &command);
    config.allowed_mutation_tools = Vec::new();
    let (app, store, _) = build_write_operator_app(
        workspace,
        single_config_catalog(config),
        vec![write_stdio_trust_policy("doc_writer")?],
        false,
        client,
    )
    .await?;
    seed_stale_write_grant(&store, "doc_writer").await?;
    let evidence = app
        .diagnostics()
        .check_mcp_server_for_operator("doc_writer")
        .await?;
    assert_eq!(evidence.runtime_state, "blocked");
    assert_eq!(evidence.reason_code, "mcp.config.mutation_tools_required");
    assert_eq!(evidence.grant_status.as_deref(), Some("missing"));
    assert!(store
        .list_mcp_tool_grants_for_server(&server_id)
        .await?
        .is_empty());
    Ok(())
}

#[tokio::test]
async fn stdio_write_check_rejects_symlinked_mutation_scope_component() -> Result<()> {
    let workspace = unique_workspace("mcp-stdio-write-symlink")?;
    let outside = unique_workspace("mcp-stdio-write-symlink-outside")?;
    let command = create_linux_write_bundle(&workspace, "bundles/doc-writer")?;
    let link = workspace.join("linked");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, &link)?;
    #[cfg(windows)]
    if std::os::windows::fs::symlink_dir(&outside, &link).is_err() {
        return Ok(());
    }
    let mut config = write_stdio_operator_config("doc_writer", &command);
    config.mutation_scope = Some("linked/out".to_owned());
    let client = CountingMcpClient::ready("doc_writer");
    let (app, store, _) = build_write_operator_app(
        workspace,
        single_config_catalog(config),
        vec![write_stdio_trust_policy("doc_writer")?],
        false,
        client,
    )
    .await?;
    seed_stale_write_grant(&store, "doc_writer").await?;
    let evidence = app
        .diagnostics()
        .check_mcp_server_for_operator("doc_writer")
        .await?;
    assert_eq!(evidence.runtime_state, "blocked");
    assert_eq!(
        evidence.reason_code,
        "mcp.config.invalid_mutation_scope"
    );
    let server_id = McpServerId::new("doc_writer")?;
    assert!(store
        .list_mcp_tool_grants_for_server(&server_id)
        .await?
        .is_empty());
    Ok(())
}

fn write_remote_http_operator_config(server_id: &str) -> McpOperatorConfigInput {
    McpOperatorConfigInput {
        server_id: server_id.to_owned(),
        display_name: "GitHub Remote MCP".to_owned(),
        enabled: true,
        transport: "http".to_owned(),
        endpoint_url: Some("https://mcp.example.com/rpc".to_owned()),
        timeout_secs: 5,
        connect_timeout_secs: 2,
        request_timeout_secs: 2,
        tool_execution_timeout_secs: 30,
        max_response_bytes: 65_536,
        allow_localhost: false,
        allow_insecure_http: false,
        startup_policy: "manual".to_owned(),
        allowed_tool_names: vec![
            "list_issues".to_owned(),
            "create_issue".to_owned(),
            "close_issue".to_owned(),
        ],
        allowed_mutation_tools: vec!["create_issue".to_owned(), "close_issue".to_owned()],
        mutation_risk_class: Some("write_external".to_owned()),
        mutation_scope: None,
        mutation_grant_ttl_secs: 86_400,
        mutation_max_input_bytes: 65_536,
        mutation_max_output_bytes: 65_536,
        read_only: false,
        operator_attest_read_only: false,
        ..Default::default()
    }
}

fn write_remote_http_trust_policy(server_id: &str) -> Result<ExternalSourceTrustPolicy> {
    http_mcp_trust_policy_for_test(
        "00000000-0000-0000-0000-000000000751",
        &format!("mcp.{server_id}"),
    )
}

#[tokio::test]
async fn remote_write_check_reconciles_live_probed_grants_and_reports_ready_and_partial()
-> Result<()> {
    let workspace = unique_workspace("mcp-remote-write-partial-ready")?;
    let config = write_remote_http_operator_config("github_remote");
    let server_id = McpServerId::new("github_remote")?;

    // Case A: close_issue has read_only_hint == Some(true) -> conflict, partial grant_status.
    let partial_client = CountingMcpClient::with_catalog(
        "github_remote",
        vec![
            McpToolDescriptor {
                name: "list_issues".to_owned(),
                description: "List issues".to_owned(),
                input_schema_json: r#"{"type":"object"}"#.to_owned(),
                read_only: true,
                read_only_hint: Some(true),
            },
            McpToolDescriptor {
                name: "create_issue".to_owned(),
                description: "Create issue".to_owned(),
                input_schema_json: r#"{"type":"object"}"#.to_owned(),
                read_only: false,
                read_only_hint: Some(false),
            },
            McpToolDescriptor {
                name: "close_issue".to_owned(),
                description: "Close issue".to_owned(),
                input_schema_json: r#"{"type":"object"}"#.to_owned(),
                read_only: false,
                read_only_hint: Some(true),
            },
        ],
        vec![],
    );
    let (app, store, database_url) = build_write_operator_app(
        workspace.clone(),
        single_config_catalog(config.clone()),
        vec![write_remote_http_trust_policy("github_remote")?],
        false,
        partial_client,
    )
    .await?;

    let evidence = app
        .diagnostics()
        .check_mcp_server_for_operator("github_remote")
        .await?;
    assert_eq!(evidence.runtime_state, "ready");
    assert_eq!(evidence.grant_status.as_deref(), Some("partial"));
    assert_eq!(evidence.active_mutation_grant_count, 1);
    assert_eq!(evidence.mutation_scope, None);
    assert_eq!(
        evidence.descriptor_hint_conflicts,
        vec!["close_issue".to_owned()]
    );

    let grants = store.list_mcp_tool_grants_for_server(&server_id).await?;
    assert_eq!(grants.len(), 1);
    assert_eq!(grants[0].normalized_tool_name(), "mcp.github_remote.create_issue");
    assert_eq!(grants[0].risk_class(), McpToolRiskClass::WriteExternal);
    assert_eq!(grants[0].sandbox_profile(), Some("EXTERNAL_MUTATION"));
    assert_eq!(grants[0].network_scope(), Some("https://mcp.example.com"));
    assert_eq!(grants[0].approval_mode(), Some("single_use"));
    assert_eq!(grants[0].policy_revision(), Some("v0.34.0-mcp-remote-write"));

    let inspected = app
        .extensions()
        .inspect_mcp_server_for_operator("github_remote".into())
        .await?;
    assert_eq!(inspected.grant_status.as_deref(), Some("partial"));
    assert_eq!(inspected.active_mutation_grant_count, 1);
    assert_eq!(
        inspected.mutation_risk_class.as_deref(),
        Some("write_external")
    );
    assert_eq!(
        inspected.network_scope.as_deref(),
        Some("https://mcp.example.com")
    );
    assert_eq!(
        inspected.descriptor_hint_conflicts,
        vec!["close_issue".to_owned()]
    );

    // Case B: both mutation tools non-conflicting -> grant_status == "ready".
    let ready_client = CountingMcpClient::with_catalog(
        "github_remote",
        vec![
            McpToolDescriptor {
                name: "list_issues".to_owned(),
                description: "List issues".to_owned(),
                input_schema_json: r#"{"type":"object"}"#.to_owned(),
                read_only: true,
                read_only_hint: Some(true),
            },
            McpToolDescriptor {
                name: "create_issue".to_owned(),
                description: "Create issue".to_owned(),
                input_schema_json: r#"{"type":"object"}"#.to_owned(),
                read_only: false,
                read_only_hint: Some(false),
            },
            McpToolDescriptor {
                name: "close_issue".to_owned(),
                description: "Close issue".to_owned(),
                input_schema_json: r#"{"type":"object"}"#.to_owned(),
                read_only: false,
                read_only_hint: None,
            },
        ],
        vec![],
    );
    let ready_app = build_write_operator_app_with_store(
        &store,
        database_url,
        workspace,
        single_config_catalog(config),
        false,
        ready_client,
    )
    .await?;
    let ready_evidence = ready_app
        .diagnostics()
        .check_mcp_server_for_operator("github_remote")
        .await?;
    assert_eq!(ready_evidence.runtime_state, "ready");
    assert_eq!(ready_evidence.grant_status.as_deref(), Some("ready"));
    assert_eq!(ready_evidence.active_mutation_grant_count, 2);
    assert!(ready_evidence.descriptor_hint_conflicts.is_empty());

    let ready_inspected = ready_app
        .extensions()
        .inspect_mcp_server_for_operator("github_remote".into())
        .await?;
    assert_eq!(ready_inspected.grant_status.as_deref(), Some("ready"));
    assert_eq!(ready_inspected.active_mutation_grant_count, 2);
    Ok(())
}

async fn seed_remote_write_grant(
    store: &SqliteRuntimeStateStore,
    server_id: &McpServerId,
) -> Result<()> {
    let grant = McpToolGrant::remote_mutation(
        server_id.clone(),
        "mcp.github_remote.create_issue".to_owned(),
        McpToolRiskClass::WriteExternal,
        "https://mcp.example.com",
        65_536,
        65_536,
        Some("2099-01-01T00:00:00Z".to_owned()),
        "v0.34.0-mcp-remote-write",
    )?;
    store.upsert_mcp_tool_grant(grant).await?;
    Ok(())
}

#[tokio::test]
async fn remote_write_check_purges_grants_on_team_trust_disable_probe_failure_and_readonly_switch()
-> Result<()> {
    let workspace = unique_workspace("mcp-remote-write-purges")?;
    let config = write_remote_http_operator_config("github_remote");
    let server_id = McpServerId::new("github_remote")?;

    // 1. team_enforced == true purges grants.
    let (team_app, team_store, _) = build_write_operator_app(
        workspace.clone(),
        single_config_catalog(config.clone()),
        vec![write_remote_http_trust_policy("github_remote")?],
        true,
        CountingMcpClient::ready("github_remote"),
    )
    .await?;
    seed_remote_write_grant(&team_store, &server_id).await?;
    let team_ev = team_app
        .diagnostics()
        .check_mcp_server_for_operator("github_remote")
        .await?;
    assert_eq!(team_ev.runtime_state, "blocked");
    assert_eq!(team_ev.reason_code, "mcp.mutation.personal_edition_required");
    assert_eq!(team_ev.grant_status.as_deref(), Some("blocked_edition"));
    assert!(team_store
        .list_mcp_tool_grants_for_server(&server_id)
        .await?
        .is_empty());

    // 2. Untrusted (missing trust policy) purges grants.
    let (untrusted_app, untrusted_store, _) = build_write_operator_app(
        workspace.clone(),
        single_config_catalog(config.clone()),
        vec![],
        false,
        CountingMcpClient::ready("github_remote"),
    )
    .await?;
    seed_remote_write_grant(&untrusted_store, &server_id).await?;
    let untrusted_ev = untrusted_app
        .diagnostics()
        .check_mcp_server_for_operator("github_remote")
        .await?;
    assert_eq!(untrusted_ev.runtime_state, "blocked");
    assert_eq!(untrusted_ev.grant_status.as_deref(), Some("blocked_trust"));
    assert!(untrusted_store
        .list_mcp_tool_grants_for_server(&server_id)
        .await?
        .is_empty());

    // 3. Disabled server purges grants.
    let mut disabled_cfg = config.clone();
    disabled_cfg.enabled = false;
    let (disabled_app, disabled_store, _) = build_write_operator_app(
        workspace.clone(),
        single_config_catalog(disabled_cfg),
        vec![write_remote_http_trust_policy("github_remote")?],
        false,
        CountingMcpClient::ready("github_remote"),
    )
    .await?;
    seed_remote_write_grant(&disabled_store, &server_id).await?;
    let disabled_ev = disabled_app
        .diagnostics()
        .check_mcp_server_for_operator("github_remote")
        .await?;
    assert_eq!(disabled_ev.runtime_state, "disabled");
    assert!(disabled_store
        .list_mcp_tool_grants_for_server(&server_id)
        .await?
        .is_empty());

    // 4. Failed initialize probe purges grants.
    let (fail_app, fail_store, _) = build_write_operator_app(
        workspace.clone(),
        single_config_catalog(config.clone()),
        vec![write_remote_http_trust_policy("github_remote")?],
        false,
        CountingMcpClient::initialize_error("github_remote", "connection refused"),
    )
    .await?;
    seed_remote_write_grant(&fail_store, &server_id).await?;
    let fail_ev = fail_app
        .diagnostics()
        .check_mcp_server_for_operator("github_remote")
        .await?;
    assert_eq!(fail_ev.runtime_state, "degraded");
    assert_eq!(fail_ev.grant_status.as_deref(), Some("missing"));
    assert!(fail_store
        .list_mcp_tool_grants_for_server(&server_id)
        .await?
        .is_empty());

    // 5. Switching config back to read_only = true purges grants.
    let mut ro_cfg = config;
    ro_cfg.read_only = true;
    ro_cfg.allowed_mutation_tools.clear();
    ro_cfg.mutation_risk_class = None;
    let (ro_app, ro_store, _) = build_write_operator_app(
        workspace,
        single_config_catalog(ro_cfg),
        vec![write_remote_http_trust_policy("github_remote")?],
        false,
        CountingMcpClient::ready("github_remote"),
    )
    .await?;
    seed_remote_write_grant(&ro_store, &server_id).await?;
    let ro_ev = ro_app
        .diagnostics()
        .check_mcp_server_for_operator("github_remote")
        .await?;
    assert_eq!(ro_ev.runtime_state, "ready");
    assert!(ro_store
        .list_mcp_tool_grants_for_server(&server_id)
        .await?
        .is_empty());

    Ok(())
}
