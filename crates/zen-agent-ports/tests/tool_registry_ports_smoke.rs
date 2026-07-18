use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    ApprovalRequestId, ApprovalRequestRecord, McpRegistryCandidate, McpRegistryCandidateId,
    McpRegistryCandidateInput, McpRegistryCandidateState, McpRegistryDraft, McpRegistryDraftInput,
    McpServerId, McpTransport, RememberedApprovalDecision, SessionId, TaskId, ToolBackend,
    ToolCategory, ToolInputSchema, ToolScope, ToolSpec, WorkspaceId,
};
use zen_agent_ports::{
    ApprovalRequestStorePort, McpConfigStorePort, McpRegistryStorePort, ToolRegistryConflict,
    ToolRegistryPort, ToolSpecQuery,
};

#[derive(Default)]
struct FakeMcpRegistryStore;

#[async_trait]
impl McpRegistryStorePort for FakeMcpRegistryStore {
    async fn create_candidate(
        &self,
        candidate: McpRegistryCandidate,
    ) -> Result<McpRegistryCandidate> {
        Ok(candidate)
    }

    async fn get_candidate(
        &self,
        _candidate_id: &McpRegistryCandidateId,
    ) -> Result<Option<McpRegistryCandidate>> {
        Ok(None)
    }

    async fn update_candidate(
        &self,
        candidate: McpRegistryCandidate,
    ) -> Result<McpRegistryCandidate> {
        Ok(candidate)
    }

    async fn mark_superseded_candidates_stale(
        &self,
        _candidate: &McpRegistryCandidate,
    ) -> Result<()> {
        Ok(())
    }

    async fn save_draft(&self, draft: McpRegistryDraft) -> Result<McpRegistryDraft> {
        Ok(draft)
    }

    async fn get_draft(
        &self,
        _candidate_id: &McpRegistryCandidateId,
        _draft_digest: &str,
    ) -> Result<Option<McpRegistryDraft>> {
        Ok(None)
    }
}

struct FakeApprovalStore;

#[async_trait]
impl ApprovalRequestStorePort for FakeApprovalStore {
    async fn list_expired_pending_approvals(
        &self,
        _now: OffsetDateTime,
        _limit: usize,
    ) -> Result<Vec<ApprovalRequestRecord>> {
        Ok(Vec::new())
    }

    async fn list_fail_closed_denied_approvals_needing_completion(
        &self,
        _limit: usize,
    ) -> Result<Vec<ApprovalRequestRecord>> {
        Ok(Vec::new())
    }

    async fn resolve_pending_approval(
        &self,
        _approval_request_id: &ApprovalRequestId,
        _decision: zen_agent_domain::ApprovalRequestState,
        _note: &str,
        _now: OffsetDateTime,
    ) -> Result<zen_agent_ports::ApprovalResolutionAttempt> {
        Err(anyhow::anyhow!("unused"))
    }

    async fn create_approval_request(
        &self,
        _approval: ApprovalRequestRecord,
    ) -> Result<ApprovalRequestRecord> {
        unimplemented!()
    }
    async fn get_approval_request(
        &self,
        _approval_request_id: &ApprovalRequestId,
    ) -> Result<Option<ApprovalRequestRecord>> {
        Ok(None)
    }
    async fn update_approval_request(
        &self,
        _approval: ApprovalRequestRecord,
    ) -> Result<ApprovalRequestRecord> {
        unimplemented!()
    }
    async fn get_latest_approval_for_task(
        &self,
        _task_id: &TaskId,
    ) -> Result<Option<ApprovalRequestRecord>> {
        Ok(None)
    }
    async fn get_latest_approval_for_session(
        &self,
        _session_id: &SessionId,
    ) -> Result<Option<ApprovalRequestRecord>> {
        Ok(None)
    }
    async fn remember_approval_decision(
        &self,
        _decision: RememberedApprovalDecision,
    ) -> Result<RememberedApprovalDecision> {
        unimplemented!()
    }
    async fn find_remembered_approval_decision(
        &self,
        _profile_id: &str,
        _pattern_key: &str,
    ) -> Result<Vec<RememberedApprovalDecision>> {
        Ok(Vec::new())
    }
    async fn list_remembered_approval_decisions(
        &self,
        _profile_id: &str,
    ) -> Result<Vec<RememberedApprovalDecision>> {
        Ok(Vec::new())
    }
    async fn revoke_remembered_approval_decision(
        &self,
        _profile_id: &str,
        _remembered_approval_id: &str,
    ) -> Result<bool> {
        Ok(false)
    }
}

fn mcp_candidate() -> McpRegistryCandidate {
    McpRegistryCandidate::new(McpRegistryCandidateInput {
        registry_id: "official-registry".to_owned(),
        server_package_id: "docs-server".to_owned(),
        version: "1.2.3".to_owned(),
        manifest_digest: format!("sha256:{}", "a".repeat(64)),
        artifact_digest: None,
        publisher_key_id: "publisher-docs".to_owned(),
        registry_key_id: "registry-root-1".to_owned(),
        state: McpRegistryCandidateState::Validated,
    })
    .expect("candidate")
}

#[tokio::test]
async fn mcp_registry_port_exposes_candidate_and_immutable_draft_operations() -> Result<()> {
    let store = FakeMcpRegistryStore;
    let candidate = store.create_candidate(mcp_candidate()).await?;
    let draft = McpRegistryDraft::new(McpRegistryDraftInput {
        candidate,
        transport: McpTransport::Stdio,
        endpoint_or_command: "zen-docs-mcp".to_owned(),
        args: vec!["--read-only".to_owned()],
        allowed_tool_names: vec!["mcp.docs-server.search".to_owned()],
        trust_policy_digest: format!("sha256:{}", "b".repeat(64)),
        artifact_reference: "oci://example.invalid/docs@sha256:artifact".to_owned(),
        oauth_registration_id: None,
        expires_at: None,
    })?;

    assert_eq!(
        store.save_draft(draft.clone()).await?.digest(),
        draft.digest()
    );
    assert!(store
        .get_draft(draft.candidate().candidate_id(), draft.digest())
        .await?
        .is_none());
    Ok(())
}

#[tokio::test]
async fn mcp_approval_store_consumption_requires_exact_pending_binding() -> Result<()> {
    let store = FakeApprovalStore;
    let binding =
        zen_agent_domain::McpApprovalBinding::new(zen_agent_domain::McpApprovalBindingInput {
            workspace_id: WorkspaceId("workspace-a".to_owned()),
            server_id: McpServerId::new("docs-server")?,
            raw_tool_name: "search".to_owned(),
            canonical_input_digest: format!("sha256:{}", "a".repeat(64)),
            grant_revision: "grant-1".to_owned(),
            policy_revision: "policy-1".to_owned(),
            config_digest: format!("sha256:{}", "b".repeat(64)),
            catalog_snapshot_digest: format!("sha256:{}", "c".repeat(64)),
            trust_digest: format!("sha256:{}", "d".repeat(64)),
            descriptor_digest: format!("sha256:{}", "e".repeat(64)),
            expires_at: OffsetDateTime::now_utc(),
        })?;
    let result = store
        .consume_mcp_approval_if_pending(
            &ApprovalRequestId(Uuid::new_v4()),
            binding.digest(),
            OffsetDateTime::now_utc(),
        )
        .await;
    assert!(
        result.is_err(),
        "stores without MCP support must fail closed"
    );
    Ok(())
}

fn _requires_config_store_port<T: McpConfigStorePort>() {}

#[derive(Debug, Default)]
struct FakeToolRegistry;

#[async_trait]
impl ToolRegistryPort for FakeToolRegistry {
    async fn list_tools(&self, _query: ToolSpecQuery) -> Result<Vec<ToolSpec>> {
        Ok(vec![
            ToolSpec::native(
                "native.echo",
                "Echo text through native Rust",
                ToolInputSchema::object(vec![("text".to_owned(), "string".to_owned())]),
            ),
            ToolSpec::legacy_compat(
                "legacy.echo",
                "Echo text through legacy compatibility",
                ToolInputSchema::object(vec![("text".to_owned(), "string".to_owned())]),
            ),
        ])
    }

    async fn get_tool(&self, tool_name: &str) -> Result<Option<ToolSpec>> {
        Ok(self
            .list_tools(ToolSpecQuery::all())
            .await?
            .into_iter()
            .find(|tool| tool.name == tool_name))
    }
}

#[tokio::test]
async fn registry_lists_native_tools_before_legacy_fallbacks() -> Result<()> {
    let registry = FakeToolRegistry;
    let tools = registry.list_tools(ToolSpecQuery::all()).await?;

    assert_eq!(tools[0].name, "native.echo");
    assert_eq!(tools[0].execution_mode.as_str(), "NATIVE");
    assert_eq!(tools[1].execution_mode.as_str(), "LEGACY_COMPAT");
    Ok(())
}

#[test]
fn tool_spec_query_supports_metadata_filters_without_forcing_callers() {
    let all = ToolSpecQuery::all();
    assert!(!all.high_frequency_only);
    assert!(all.toolset.is_none());
    assert!(all.category.is_none());
    assert!(all.scope.is_none());
    assert!(all.availability.is_none());
    assert!(all.backend.is_none());

    let query = ToolSpecQuery::all()
        .high_frequency_only()
        .with_toolset("filesystem")
        .with_category(ToolCategory::Filesystem)
        .with_scope(ToolScope::ModelVisible)
        .with_backend(ToolBackend::NativeBuiltin);

    assert!(query.high_frequency_only);
    assert_eq!(query.toolset.as_deref(), Some("filesystem"));
    assert_eq!(query.category, Some(ToolCategory::Filesystem));
    assert_eq!(query.scope, Some(ToolScope::ModelVisible));
    assert_eq!(query.backend, Some(ToolBackend::NativeBuiltin));
}

#[test]
fn tool_spec_query_can_filter_by_backend() {
    let query = ToolSpecQuery::all().with_backend(ToolBackend::NativeBuiltin);
    assert_eq!(query.backend, Some(ToolBackend::NativeBuiltin));
}

#[test]
fn tool_registry_conflict_contract_is_stable() {
    let conflict = ToolRegistryConflict {
        tool_name: "native.echo".to_owned(),
        source_names: vec!["static_builtin".to_owned(), "legacy_compat".to_owned()],
        reason: "duplicate tool name across registry sources".to_owned(),
    };

    assert_eq!(conflict.tool_name, "native.echo");
    assert_eq!(
        conflict.source_names,
        vec!["static_builtin".to_owned(), "legacy_compat".to_owned()]
    );
    assert_eq!(
        conflict.reason,
        "duplicate tool name across registry sources"
    );
}

#[tokio::test]
async fn registry_default_conflicts_are_empty_for_simple_ports() -> Result<()> {
    let registry = FakeToolRegistry;
    let conflicts = registry.list_conflicts().await?;

    assert!(conflicts.is_empty());
    Ok(())
}
