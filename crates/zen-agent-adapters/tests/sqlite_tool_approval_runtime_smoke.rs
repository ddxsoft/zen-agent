use anyhow::Result;
use std::path::PathBuf;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    ApprovalRequestId, ApprovalRequestRecord, ApprovalRequestState, ApprovalSafetyContext,
    SessionId, SessionLifecycleState, SessionRecord, TaskId, TaskLifecycleState, TaskRecord,
    ToolCallId, ToolCallLifecycleState, ToolCallRecord,
};
use zen_agent_ports::{
    ApprovalRequestStorePort, SessionStorePort, TaskStorePort, ToolCallStorePort,
};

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
        session_id: SessionId(Uuid::new_v4()),
        workspace_id: "default".to_owned(),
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
