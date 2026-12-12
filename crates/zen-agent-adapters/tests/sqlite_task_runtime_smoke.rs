use anyhow::Result;
use sqlx::{sqlite::SqliteConnectOptions, ConnectOptions, Connection, SqliteConnection};
use std::{path::PathBuf, str::FromStr};
use time::OffsetDateTime;
use tokio::time::{timeout, Duration};
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    ApprovalRequestId, ApprovalRequestRecord, ApprovalRequestState, DelegatedTaskPlanId,
    DelegatedTaskPlanRecord, DelegatedTaskScope, SessionId, SessionLifecycleState, SessionRecord,
    TaskEventId, TaskEventKind, TaskEventRecord, TaskGraphEdge, TaskGraphEdgeId,
    TaskGraphPropagationPolicy, TaskId, TaskLifecycleState, TaskRecord, TaskRelationshipKind,
};
use zen_agent_ports::{
    ApprovalRequestStorePort, SessionStorePort, TaskDelegationPlanStorePort, TaskEventStorePort,
    TaskGraphStorePort, TaskStorePort,
};

#[tokio::test]
async fn sqlite_store_persists_task_and_task_events_across_reopen() -> Result<()> {
    let db_url = temp_sqlite_database_url("task-runtime");

    let first = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_idle_session();
    first.create_session(session.clone()).await?;
    let task = make_queued_task(session.session_id.clone());
    first.create_task(task.clone()).await?;
    first
        .append_task_event(make_task_created_event(&task, 1))
        .await?;
    drop(first);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let loaded = reopened.get_task(&task.task_id).await?;
    let listed = reopened.list_tasks().await?;
    let events = reopened.list_task_events(&task.task_id).await?;
    let delta_events = reopened.list_task_events_after(&task.task_id, 0).await?;

    assert!(loaded.is_some());
    assert_eq!(listed.len(), 1);
    assert_eq!(events.len(), 1);
    assert_eq!(delta_events.len(), 1);
    assert_eq!(events[0].event_kind, TaskEventKind::TaskCreated);
    Ok(())
}

#[tokio::test]
async fn sqlite_store_returns_latest_approval_for_task() -> Result<()> {
    let db_url = temp_sqlite_database_url("task-approval-runtime");

    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_idle_session();
    let task = make_queued_task(session.session_id.clone());
    store.create_session(session.clone()).await?;
    store.create_task(task.clone()).await?;
    store
        .create_approval_request(make_pending_approval_request(
            task.task_id.clone(),
            session.session_id.clone(),
        ))
        .await?;

    let latest = store
        .get_latest_approval_for_task(&task.task_id)
        .await?
        .expect("approval should exist");

    assert_eq!(latest.task_id, task.task_id);
    assert_eq!(latest.approval_state, ApprovalRequestState::Pending);
    Ok(())
}

#[tokio::test]
async fn sqlite_store_persists_task_graph_edges_across_reopen() -> Result<()> {
    let db_url = temp_sqlite_database_url("task-graph-runtime");

    let first = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_idle_session();
    first.create_session(session.clone()).await?;
    let parent = make_queued_task(session.session_id.clone());
    let child = make_queued_task(session.session_id.clone());
    first.create_task(parent.clone()).await?;
    first.create_task(child.clone()).await?;
    let edge = make_task_graph_edge(parent.task_id.clone(), child.task_id.clone())?;
    first.upsert_task_graph_edge(edge.clone()).await?;
    drop(first);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let loaded = reopened
        .get_task_graph_edge_by_child(&child.task_id)
        .await?
        .expect("child edge should be persisted");
    let children = reopened
        .list_child_task_graph_edges(&parent.task_id)
        .await?;

    assert_eq!(loaded.edge_id, edge.edge_id);
    assert_eq!(loaded.parent_task_id, parent.task_id);
    assert_eq!(loaded.child_task_id, child.task_id);
    assert_eq!(
        loaded.relationship_kind,
        TaskRelationshipKind::DelegatedSubtask
    );
    assert_eq!(children.len(), 1);
    assert_eq!(children[0].child_task_id, child.task_id);
    Ok(())
}

#[tokio::test]
async fn sqlite_store_persists_delegated_task_plans_across_reopen() -> Result<()> {
    let db_url = temp_sqlite_database_url("delegated-task-plan-runtime");

    let first = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_idle_session();
    first.create_session(session.clone()).await?;
    let parent = make_queued_task(session.session_id.clone());
    first.create_task(parent.clone()).await?;

    let mut plan = make_delegated_task_plan(parent.task_id.clone())?;
    first.upsert_delegated_task_plan(plan.clone()).await?;
    plan.reject("operator rejected scope", OffsetDateTime::UNIX_EPOCH)?;
    first.upsert_delegated_task_plan(plan.clone()).await?;
    drop(first);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let fetched = reopened
        .get_delegated_task_plan(&plan.plan_id)
        .await?
        .expect("plan should persist");
    let listed = reopened
        .list_delegated_task_plans_for_parent(&parent.task_id)
        .await?;

    assert_eq!(fetched.state.as_str(), "rejected");
    assert_eq!(fetched.review_reason, "operator rejected scope");
    assert_eq!(listed.len(), 1);
    Ok(())
}

#[tokio::test]
async fn sqlite_latest_task_read_survives_concurrent_exclusive_writer() -> Result<()> {
    let db_url = temp_sqlite_database_url("task-read-concurrency");

    let writer = SqliteRuntimeStateStore::connect(&db_url).await?;
    let reader = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_idle_session();
    let task = make_queued_task(session.session_id.clone());
    writer.create_session(session.clone()).await?;
    writer.create_task(task.clone()).await?;

    let mut locker = SqliteConnection::connect(&db_url).await?;
    sqlx::query("BEGIN EXCLUSIVE").execute(&mut locker).await?;
    sqlx::query("UPDATE tasks SET updated_at = updated_at WHERE task_id = ?1")
        .bind(task.task_id.0.to_string())
        .execute(&mut locker)
        .await?;

    let latest = timeout(
        Duration::from_secs(1),
        reader.get_latest_task_for_session(&session.session_id),
    )
    .await??
    .expect("latest task should remain readable while another connection is writing");

    assert_eq!(latest.task_id, task.task_id);
    sqlx::query("ROLLBACK").execute(&mut locker).await?;
    Ok(())
}

#[tokio::test]
async fn sqlite_turn_correlation_enforces_session_scoped_uniqueness_and_lookup() -> Result<()> {
    let db_url = temp_sqlite_database_url("task-turn-correlation");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let first_session = make_idle_session();
    let second_session = make_idle_session();
    store.create_session(first_session.clone()).await?;
    store.create_session(second_session.clone()).await?;

    let turn_id = Uuid::new_v4().to_string();
    let mut first = make_queued_task(first_session.session_id.clone());
    first.turn_id = turn_id.clone();
    store.create_task(first.clone()).await?;

    let loaded = store
        .get_task_for_turn(&first_session.session_id, &turn_id)
        .await?
        .expect("turn task should exist");
    assert_eq!(loaded.task_id, first.task_id);
    assert_eq!(loaded.turn_id, turn_id);

    let mut duplicate = make_queued_task(first_session.session_id.clone());
    duplicate.turn_id = loaded.turn_id.clone();
    assert!(store.create_task(duplicate).await.is_err());

    let mut cross_session = make_queued_task(second_session.session_id.clone());
    cross_session.turn_id = loaded.turn_id;
    store.create_task(cross_session).await?;
    Ok(())
}

#[tokio::test]
async fn sqlite_turn_correlation_reopens_legacy_task_without_turn() -> Result<()> {
    let db_url = temp_sqlite_database_url("legacy-task-turn-correlation");
    let mut connection = SqliteConnectOptions::from_str(&db_url)?
        .create_if_missing(true)
        .connect()
        .await?;
    sqlx::query(
        "CREATE TABLE tasks (task_id TEXT PRIMARY KEY, session_id TEXT NOT NULL, workspace_id TEXT NOT NULL, input_text TEXT NOT NULL, lifecycle_state TEXT NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL)",
    )
    .execute(&mut connection)
    .await?;
    drop(connection);

    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_idle_session();
    store.create_session(session.clone()).await?;
    let task_id = TaskId(Uuid::new_v4());
    let now = OffsetDateTime::now_utc().format(&time::format_description::well_known::Rfc3339)?;
    let mut legacy_writer = SqliteConnection::connect(&db_url).await?;
    sqlx::query("INSERT INTO tasks (task_id, session_id, workspace_id, input_text, lifecycle_state, created_at, updated_at) VALUES (?1, ?2, 'default', 'legacy', 'QUEUED', ?3, ?3)")
        .bind(task_id.0.to_string())
        .bind(session.session_id.0.to_string())
        .bind(now)
        .execute(&mut legacy_writer)
        .await?;
    drop(legacy_writer);
    drop(store);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let loaded = reopened.get_task(&task_id).await?.expect("legacy task");
    assert_eq!(loaded.turn_id, "");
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

fn make_queued_task(session_id: SessionId) -> TaskRecord {
    let now = OffsetDateTime::now_utc();
    TaskRecord {
        task_id: TaskId(Uuid::new_v4()),
        session_id,
        turn_id: String::new(),
        workspace_id: "default".to_owned(),
        input_text: "hello world".to_owned(),
        lifecycle_state: TaskLifecycleState::Queued,
        created_at: now,
        updated_at: now,
    }
}

fn make_task_created_event(task: &TaskRecord, sequence_no: i64) -> TaskEventRecord {
    TaskEventRecord {
        event_id: TaskEventId(Uuid::new_v4()),
        task_id: task.task_id.clone(),
        sequence_no,
        event_kind: TaskEventKind::TaskCreated,
        payload_json: format!(r#"{{"input_text":"{}"}}"#, task.input_text),
        recorded_at: OffsetDateTime::now_utc(),
    }
}

fn make_pending_approval_request(task_id: TaskId, session_id: SessionId) -> ApprovalRequestRecord {
    let now = OffsetDateTime::now_utc();
    ApprovalRequestRecord {
        approval_request_id: ApprovalRequestId(Uuid::new_v4()),
        task_id,
        session_id,
        tool_call_id: String::new(),
        source: zen_agent_domain::ApprovalSource::ExistingClient,
        expires_at: None,
        requested_action: "deploy prod".to_owned(),
        reason: "approval required".to_owned(),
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

fn make_delegated_task_plan(parent_task_id: TaskId) -> Result<DelegatedTaskPlanRecord> {
    DelegatedTaskPlanRecord::new_draft(
        DelegatedTaskPlanId(Uuid::new_v4()),
        parent_task_id,
        make_task_graph_edge(TaskId(Uuid::new_v4()), TaskId(Uuid::new_v4()))?.scope,
        TaskGraphPropagationPolicy::NoAutoCancel,
        OffsetDateTime::now_utc(),
    )
}

fn make_task_graph_edge(parent_task_id: TaskId, child_task_id: TaskId) -> Result<TaskGraphEdge> {
    TaskGraphEdge::new(
        TaskGraphEdgeId(Uuid::new_v4()),
        parent_task_id,
        child_task_id,
        TaskRelationshipKind::DelegatedSubtask,
        TaskGraphPropagationPolicy::NoAutoCancel,
        DelegatedTaskScope {
            preset: Default::default(),
            workspace_id: "default".to_owned(),
            session_id: SessionId(Uuid::from_u128(7)),
            goal: "child goal".to_owned(),
            input_summary: "summary".to_owned(),
            allowed_toolsets: vec!["core".to_owned()],
            denied_toolsets: vec!["shell".to_owned()],
            allowed_tools: vec!["native.echo".to_owned()],
            sandbox_capabilities: vec!["workspace_read".to_owned()],
            budget_cap_units: 10,
            approval_posture: "parent_or_stricter".to_owned(),
            skill_attachment_policy: "inherit_bounded".to_owned(),
            memory_context_policy: "projected_only".to_owned(),
            operator_reason: "operator test".to_owned(),
            redaction_marker: "names_only".to_owned(),
        },
        OffsetDateTime::now_utc(),
    )
}
