use anyhow::Result;
use std::path::PathBuf;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    ApprovalRequestId, ApprovalRequestRecord, ApprovalRequestState, ApprovalSafetyContext,
    ApprovalSource, McpApprovalBinding, McpApprovalBindingInput, McpApprovalConsumeOutcome,
    McpServerId, McpToolGrant, McpToolRiskClass, SessionId, SessionLifecycleState, SessionRecord,
    TaskId, TaskLifecycleState, TaskRecord, ToolCallId, ToolCallLifecycleState, ToolCallRecord,
};

#[tokio::test]
async fn sqlite_approval_expiry_round_trips_typed_source_and_tool_call() -> Result<()> {
    let db_url = temp_sqlite_database_url("approval-expiry-round-trip");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_idle_session();
    let task = make_waiting_approval_task(session.session_id.clone());
    store.create_session(session).await?;
    store.create_task(task.clone()).await?;

    let mut existing = make_pending_approval_request(&task);
    existing.tool_call_id = "tool-existing".to_owned();
    store.create_approval_request(existing.clone()).await?;
    let mut acp = make_pending_approval_request(&task);
    acp.tool_call_id = "tool-acp".to_owned();
    acp.source = ApprovalSource::AcpV0150FailClosed;
    acp.expires_at = Some(acp.created_at + time::Duration::seconds(60));
    store.create_approval_request(acp.clone()).await?;

    let loaded_existing = store
        .get_approval_request(&existing.approval_request_id)
        .await?
        .expect("existing approval");
    let loaded_acp = store
        .get_approval_request(&acp.approval_request_id)
        .await?
        .expect("acp approval");
    assert_eq!(loaded_existing.source, ApprovalSource::ExistingClient);
    assert_eq!(loaded_existing.expires_at, None);
    assert_eq!(loaded_existing.tool_call_id, "tool-existing");
    assert_eq!(loaded_acp.source, ApprovalSource::AcpV0150FailClosed);
    assert_eq!(loaded_acp.expires_at, acp.expires_at);
    assert_eq!(loaded_acp.tool_call_id, "tool-acp");
    Ok(())
}
use zen_agent_ports::{
    ApprovalRequestStorePort, ApprovalResolutionAttempt, McpToolGrantStorePort, SessionStorePort,
    TaskStorePort, ToolCallStorePort,
};

#[tokio::test]
async fn sqlite_approval_expiry_resolution_is_atomic_and_fail_closed() -> Result<()> {
    let db_url = temp_sqlite_database_url("approval-expiry-cas");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_idle_session();
    let task = make_waiting_approval_task(session.session_id.clone());
    store.create_session(session).await?;
    store.create_task(task.clone()).await?;
    let mut approval = make_pending_approval_request(&task);
    approval.source = ApprovalSource::AcpV0150FailClosed;
    approval.expires_at = Some(approval.created_at + time::Duration::seconds(60));
    store.create_approval_request(approval.clone()).await?;

    let before_expiry = approval.created_at + time::Duration::seconds(30);
    let (first, second) = tokio::join!(
        store.resolve_pending_approval(
            &approval.approval_request_id,
            ApprovalRequestState::Approved,
            "allow",
            before_expiry,
        ),
        store.resolve_pending_approval(
            &approval.approval_request_id,
            ApprovalRequestState::Denied,
            "deny",
            before_expiry,
        ),
    );
    let attempts = [first?, second?];
    assert_eq!(
        attempts
            .iter()
            .filter(|attempt| matches!(attempt, ApprovalResolutionAttempt::Resolved(_)))
            .count(),
        1
    );
    assert!(!attempts
        .iter()
        .any(|attempt| { matches!(attempt, ApprovalResolutionAttempt::ExpiredPending(_)) }));

    let mut expiring = make_pending_approval_request(&task);
    expiring.source = ApprovalSource::AcpV0150FailClosed;
    expiring.expires_at = Some(expiring.created_at + time::Duration::seconds(60));
    store.create_approval_request(expiring.clone()).await?;
    let at_expiry = expiring.expires_at.expect("expiry");
    let late_allow = store
        .resolve_pending_approval(
            &expiring.approval_request_id,
            ApprovalRequestState::Approved,
            "late allow",
            at_expiry,
        )
        .await?;
    assert!(matches!(
        late_allow,
        ApprovalResolutionAttempt::ExpiredPending(_)
    ));
    let expired_deny = store
        .resolve_pending_approval(
            &expiring.approval_request_id,
            ApprovalRequestState::Denied,
            "approval_expired_fail_closed",
            at_expiry,
        )
        .await?;
    assert!(matches!(
        expired_deny,
        ApprovalResolutionAttempt::Resolved(ref record)
            if record.approval_state == ApprovalRequestState::Denied
    ));
    let allow_after_denied = store
        .resolve_pending_approval(
            &expiring.approval_request_id,
            ApprovalRequestState::Approved,
            "cannot overwrite deny",
            at_expiry + time::Duration::seconds(1),
        )
        .await?;
    assert!(matches!(
        allow_after_denied,
        ApprovalResolutionAttempt::AlreadyResolved(ref record)
            if record.approval_state == ApprovalRequestState::Denied
    ));
    Ok(())
}

#[tokio::test]
async fn sqlite_approval_expiry_queries_are_bounded_and_task_aware() -> Result<()> {
    let db_url = temp_sqlite_database_url("approval-expiry-query");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_idle_session();
    let task = make_waiting_approval_task(session.session_id.clone());
    store.create_session(session).await?;
    store.create_task(task.clone()).await?;
    let mut approval = make_pending_approval_request(&task);
    approval.source = ApprovalSource::AcpV0150FailClosed;
    approval.expires_at = Some(approval.created_at + time::Duration::seconds(60));
    store.create_approval_request(approval.clone()).await?;
    let now = approval.expires_at.expect("expiry");

    let expired = store.list_expired_pending_approvals(now, 100).await?;
    assert_eq!(expired.len(), 1);
    assert!(store.list_expired_pending_approvals(now, 0).await.is_err());
    assert!(store
        .list_expired_pending_approvals(now, 101)
        .await
        .is_err());
    store
        .resolve_pending_approval(
            &approval.approval_request_id,
            ApprovalRequestState::Denied,
            "approval_expired_fail_closed",
            now,
        )
        .await?;
    let needing_completion = store
        .list_fail_closed_denied_approvals_needing_completion(100)
        .await?;
    assert_eq!(needing_completion.len(), 1);
    assert_eq!(
        needing_completion[0].approval_request_id,
        approval.approval_request_id
    );
    Ok(())
}

#[tokio::test]
async fn sqlite_mcp_tool_grant_round_trips_exact_tool_and_expiry() -> Result<()> {
    let db_url = temp_sqlite_database_url("mcp-tool-grant");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let server_id = McpServerId::new("patcher")?;
    let grant = McpToolGrant::mutation(
        server_id.clone(),
        "mcp.patcher.apply_patch".to_owned(),
        McpToolRiskClass::WriteWorkspace,
        Some("WORKSPACE_WRITE".to_owned()),
        "docs/out",
        "no_external_access",
        4096,
        8192,
        "single_use",
        Some("2030-01-01T00:00:00Z".to_owned()),
        "policy-v1",
    )?;
    store.upsert_mcp_tool_grant(grant.clone()).await?;

    assert_eq!(
        store
            .get_mcp_tool_grant(&server_id, "mcp.patcher.apply_patch")
            .await?,
        Some(grant)
    );
    assert!(store
        .get_mcp_tool_grant(&server_id, "mcp.patcher.other")
        .await?
        .is_none());
    Ok(())
}

#[tokio::test]
async fn sqlite_store_persists_tool_calls_and_approval_requests_across_reopen() -> Result<()> {
    let db_url = temp_sqlite_database_url("tool-approval-runtime");

    let first = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_idle_session();
    let task = make_waiting_approval_task(session.session_id.clone());
    let tool_call = make_requested_tool_call(&task);
    let approval = make_pending_approval_request(&task);

    first.create_session(session.clone()).await?;
    first.create_task(task.clone()).await?;
    first.create_tool_call(tool_call.clone()).await?;
    first.create_approval_request(approval.clone()).await?;
    drop(first);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let tool_calls = reopened.list_task_tool_calls(&task.task_id).await?;
    let loaded_approval = reopened
        .get_approval_request(&approval.approval_request_id)
        .await?;

    assert_eq!(tool_calls.len(), 1);
    assert!(loaded_approval.is_some());
    assert_eq!(
        loaded_approval.unwrap().approval_state,
        ApprovalRequestState::Pending
    );
    Ok(())
}

#[tokio::test]
async fn sqlite_mcp_approval_consumes_matching_binding_once() -> Result<()> {
    let db_url = temp_sqlite_database_url("mcp-approval-consume");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_idle_session();
    let task = make_waiting_approval_task(session.session_id.clone());
    let mut approval = make_pending_approval_request(&task);
    approval.approval_state = ApprovalRequestState::Approved;
    store.create_session(session).await?;
    store.create_task(task).await?;
    store.create_approval_request(approval.clone()).await?;
    let binding = McpApprovalBinding::new(McpApprovalBindingInput {
        workspace_id: zen_agent_domain::WorkspaceId("workspace-a".to_owned()),
        server_id: McpServerId::new("docs-server")?,
        raw_tool_name: "write".to_owned(),
        canonical_input_digest: format!("sha256:{}", "a".repeat(64)),
        grant_revision: "g1".to_owned(),
        policy_revision: "p1".to_owned(),
        config_digest: format!("sha256:{}", "b".repeat(64)),
        catalog_snapshot_digest: format!("sha256:{}", "c".repeat(64)),
        trust_digest: format!("sha256:{}", "d".repeat(64)),
        descriptor_digest: format!("sha256:{}", "e".repeat(64)),
        expires_at: OffsetDateTime::now_utc() + time::Duration::minutes(5),
    })?;
    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    sqlx::query("UPDATE approval_requests SET mcp_mutation = 1, mcp_approval_binding_digest = ?1, mcp_approval_expires_at = ?2 WHERE approval_request_id = ?3")
        .bind(binding.digest().as_str()).bind((OffsetDateTime::now_utc() + time::Duration::minutes(5)).format(&time::format_description::well_known::Rfc3339)?)
        .bind(approval.approval_request_id.0.to_string()).execute(&pool).await?;
    let now = OffsetDateTime::now_utc();
    let (first, second) = tokio::join!(
        store.consume_mcp_approval_if_pending(&approval.approval_request_id, binding.digest(), now),
        store.consume_mcp_approval_if_pending(&approval.approval_request_id, binding.digest(), now),
    );
    let outcomes = [first?, second?];
    assert!(outcomes.contains(&McpApprovalConsumeOutcome::Consumed));
    assert!(outcomes.contains(&McpApprovalConsumeOutcome::AlreadyConsumed));
    Ok(())
}

#[tokio::test]
async fn sqlite_store_persists_approval_safety_context_and_remembered_decision() -> Result<()> {
    let db_url = temp_sqlite_database_url("approval-safety");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_idle_session();
    let task = make_waiting_approval_task(session.session_id.clone());
    let mut approval = make_pending_approval_request(&task);
    approval.safety_context = Some(ApprovalSafetyContext {
        command: Some("cargo test -q".to_owned()),
        path: None,
        workspace_root: Some("E:/taiyi-soft/zen-agent".to_owned()),
        authorization_root: Some("E:/taiyi-soft/zen-agent".to_owned()),
        working_directory: Some("E:/taiyi-soft/zen-agent/crates".to_owned()),
        sandbox_profile_name: "WORKSPACE_SHELL".to_owned(),
        estimated_tool_units: 3,
        risk_reason: "shell command can read workspace state".to_owned(),
        pattern_key:
            "profile:local|tool:native.shell.run|sandbox:WORKSPACE_SHELL|command:cargo test -q"
                .to_owned(),
        operator_explanation: "Runs a shell command inside the configured workspace.".to_owned(),
    });
    approval.approval_pattern_key = approval
        .safety_context
        .as_ref()
        .map(|context| context.pattern_key.clone());
    approval.operator_explanation = approval
        .safety_context
        .as_ref()
        .map(|context| context.operator_explanation.clone());

    store.create_session(session).await?;
    store.create_task(task).await?;
    let created = store.create_approval_request(approval).await?;
    let reloaded = store
        .get_approval_request(&created.approval_request_id)
        .await?
        .expect("approval");
    assert_eq!(
        reloaded
            .safety_context
            .as_ref()
            .unwrap()
            .estimated_tool_units,
        3
    );
    let safety_context = reloaded.safety_context.as_ref().unwrap();
    assert_eq!(
        safety_context.authorization_root.as_deref(),
        Some("E:/taiyi-soft/zen-agent")
    );
    assert_eq!(
        safety_context.working_directory.as_deref(),
        Some("E:/taiyi-soft/zen-agent/crates")
    );

    store
        .remember_approval_decision(zen_agent_domain::RememberedApprovalDecision {
            remembered_approval_id: uuid::Uuid::new_v4().to_string(),
            profile_id: "local".to_owned(),
            pattern_key: reloaded.approval_pattern_key.clone().expect("pattern"),
            decision: "APPROVED".to_owned(),
            note: "approved for local test".to_owned(),
            created_at: time::OffsetDateTime::now_utc(),
        })
        .await?;

    let remembered = store.list_remembered_approval_decisions("local").await?;
    assert_eq!(remembered.len(), 1);
    assert_eq!(remembered[0].decision, "APPROVED");
    Ok(())
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    sqlite_url_from_path(path)
}

fn sqlite_url_from_path(path: PathBuf) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}

fn make_idle_session() -> SessionRecord {
    let now = OffsetDateTime::now_utc();
    SessionRecord {
        owner_id: zen_agent_domain::UserId::local_single_user(),
        project_id: None,
        repository_binding_id: None,
        repository_binding_version: None,
        base_sha: None,
        head_branch: None,
        session_id: SessionId(Uuid::new_v4()),
        workspace_id: "default".to_owned(),
        authorization_root: std::env::temp_dir(),
        working_directory: std::env::temp_dir(),
        lifecycle_state: SessionLifecycleState::Idle,
        created_at: now,
        updated_at: now,
    }
}

fn make_waiting_approval_task(session_id: SessionId) -> TaskRecord {
    let now = OffsetDateTime::now_utc();
    TaskRecord {
        task_id: TaskId(Uuid::new_v4()),
        session_id,
        turn_id: String::new(),
        workspace_id: "default".to_owned(),
        input_text: "approval:deploy prod".to_owned(),
        lifecycle_state: TaskLifecycleState::WaitingApproval,
        created_at: now,
        updated_at: now,
    }
}

fn make_requested_tool_call(task: &TaskRecord) -> ToolCallRecord {
    let now = OffsetDateTime::now_utc();
    ToolCallRecord {
        tool_call_id: ToolCallId(Uuid::new_v4()),
        task_id: task.task_id.clone(),
        session_id: task.session_id.clone(),
        tool_name: "echo".to_owned(),
        input_json: r#"{"text":"hello world"}"#.to_owned(),
        lifecycle_state: ToolCallLifecycleState::Requested,
        output_json: None,
        created_at: now,
        updated_at: now,
    }
}

fn make_pending_approval_request(task: &TaskRecord) -> ApprovalRequestRecord {
    let now = OffsetDateTime::now_utc();
    ApprovalRequestRecord {
        approval_request_id: ApprovalRequestId(Uuid::new_v4()),
        task_id: task.task_id.clone(),
        session_id: task.session_id.clone(),
        tool_call_id: String::new(),
        source: zen_agent_domain::ApprovalSource::ExistingClient,
        expires_at: None,
        requested_action: "deploy prod".to_owned(),
        reason: "needs operator approval".to_owned(),
        safety_context: None,
        approval_pattern_key: None,
        operator_explanation: None,
        approval_state: ApprovalRequestState::Pending,
        resolution_note: None,
        created_at: now,
        updated_at: now,
        resolved_at: None,
    }
}
