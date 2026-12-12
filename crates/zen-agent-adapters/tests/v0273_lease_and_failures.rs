#[path = "support/v0273_subagents.rs"]
mod support;
use anyhow::Result;
use sqlx::{sqlite::SqliteConnectOptions, Connection, SqliteConnection};
use support::{active_parent, approve_children, review_request};
use time::Duration;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    DelegatedTaskPlanDecision, DelegatedTaskPlanState, SubagentResourceLimit, SubagentState,
};
use zen_agent_ports::{
    ChildTerminal, ClaimChild, DispatchCommit, DispatchIntent, SubagentRunStorePort,
    TaskDelegationPlanStorePort, TaskEventStorePort,
};

#[tokio::test]
async fn v0273_migration_is_idempotent() -> Result<()> {
    let temporary = tempfile::tempdir()?;
    let path = temporary.path().join("runtime.sqlite");
    let database = format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"));
    let mut connection = SqliteConnection::connect_with(
        &SqliteConnectOptions::new()
            .filename(&path)
            .create_if_missing(true),
    )
    .await?;
    sqlx::raw_sql(
        "CREATE TABLE sessions (
            session_id TEXT PRIMARY KEY, owner_id TEXT NOT NULL, project_id TEXT,
            repository_binding_id TEXT, repository_binding_version INTEGER, base_sha TEXT,
            head_branch TEXT, workspace_id TEXT NOT NULL, lifecycle_state TEXT NOT NULL,
            created_at TEXT NOT NULL, updated_at TEXT NOT NULL, authorization_root TEXT,
            working_directory TEXT
        );
        CREATE TABLE tasks (
            task_id TEXT PRIMARY KEY, session_id TEXT NOT NULL, turn_id TEXT, workspace_id TEXT NOT NULL,
            input_text TEXT NOT NULL, lifecycle_state TEXT NOT NULL, created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );
        CREATE TABLE delegated_task_plans (
            plan_id TEXT PRIMARY KEY, parent_task_id TEXT NOT NULL, scope_json TEXT NOT NULL,
            propagation_policy TEXT NOT NULL, state TEXT NOT NULL, review_reason TEXT NOT NULL,
            child_task_id TEXT, created_at TEXT NOT NULL, reviewed_at TEXT
        );
        INSERT INTO sessions (session_id, owner_id, workspace_id, lifecycle_state, created_at, updated_at)
            VALUES ('00000000-0000-4000-8000-000000000001', '00000000-0000-0000-0000-000000000000',
                    'workspace', 'idle', '2026-12-11T00:00:00Z', '2026-12-11T00:00:00Z');
        INSERT INTO tasks (task_id, session_id, workspace_id, input_text, lifecycle_state, created_at, updated_at)
            VALUES ('00000000-0000-4000-8000-000000000002', '00000000-0000-4000-8000-000000000001',
                    'workspace', 'parent', 'EXECUTING', '2026-12-11T00:00:00Z', '2026-12-11T00:00:00Z');
        INSERT INTO delegated_task_plans
            (plan_id, parent_task_id, scope_json, propagation_policy, state, review_reason, created_at)
            VALUES ('00000000-0000-4000-8000-000000000003', '00000000-0000-4000-8000-000000000002',
                    '{}', 'no_auto_cancel', 'drafted', '', '2026-12-11T00:00:00Z');",
    )
    .execute(&mut connection)
    .await?;
    connection.close().await?;

    drop(SqliteRuntimeStateStore::connect(&database).await?);
    drop(SqliteRuntimeStateStore::connect(&database).await?);
    let mut connection = SqliteConnection::connect(&database).await?;
    let session_kind: String = sqlx::query_scalar("SELECT session_kind FROM sessions")
        .fetch_one(&mut connection)
        .await?;
    let (preset, generation, deadline): (Option<String>, i64, Option<i64>) =
        sqlx::query_as("SELECT subagent_preset, lease_generation, lease_until_us FROM tasks")
            .fetch_one(&mut connection)
            .await?;
    let (request_key, deadline_on_plan): (Option<String>, Option<i64>) =
        sqlx::query_as("SELECT request_key, expires_at_us FROM delegated_task_plans")
            .fetch_one(&mut connection)
            .await?;
    assert_eq!(session_kind, "user");
    assert_eq!((preset, generation, deadline), (None, 0, None));
    assert_eq!((request_key, deadline_on_plan), (None, None));
    let child_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM subagent_runs")
        .fetch_one(&mut connection)
        .await?;
    assert_eq!(child_count, 0);
    Ok(())
}

#[tokio::test]
async fn v0273_plan_quota_last_slot() -> Result<()> {
    let (_temporary, store, _db, mut create) = active_parent().await?;
    for index in 0..3 {
        create.tool_call_id = format!("rejected-{index}");
        let plan = store
            .create_delegated_plan_atomically(create.clone())
            .await?;
        store
            .review_delegated_plan_atomically(review_request(
                &create,
                plan.plan_id,
                DelegatedTaskPlanDecision::Reject,
            ))
            .await?;
    }
    create.tool_call_id = "racer-left".into();
    let mut second = create.clone();
    second.tool_call_id = "racer-right".into();
    let (left, right) = tokio::join!(
        store.create_delegated_plan_atomically(create.clone()),
        store.create_delegated_plan_atomically(second.clone()),
    );
    let (winner, replay, denied) = match (left, right) {
        (Ok(plan), Err(error)) => (plan, &mut create, error),
        (Err(error), Ok(plan)) => (plan, &mut second, error),
        other => panic!("expected one last slot winner, got {other:?}"),
    };
    assert_eq!(denied.to_string(), "subagent.child_limit");
    replay.title = "Ignored replay text".into();
    assert_eq!(
        store
            .create_delegated_plan_atomically(replay.clone())
            .await?,
        winner
    );
    let events = store.list_task_events(&create.parent.task_id).await?;
    assert_eq!(
        events
            .iter()
            .filter(|event| event.event_kind.as_str() == "subagent.spawn.requested")
            .count(),
        4
    );
    Ok(())
}

#[tokio::test]
async fn v0273_review_single_winner() -> Result<()> {
    let (_temporary, store, mut db, create) = active_parent().await?;
    let plan = store
        .create_delegated_plan_atomically(create.clone())
        .await?;
    let approve = review_request(&create, plan.plan_id, DelegatedTaskPlanDecision::Approve);
    sqlx::query("CREATE TRIGGER fail_child_reservation BEFORE INSERT ON subagent_budget_reservations
                 WHEN NEW.child_task_id IS NOT NULL BEGIN SELECT RAISE(ABORT, 'injected W2 failure'); END")
        .execute(&mut db).await?;
    assert!(store
        .review_delegated_plan_atomically(approve.clone())
        .await
        .is_err());
    for table in [
        "subagent_runs",
        "subagent_budget_reservations",
        "task_graph_edges",
    ] {
        let count: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table}"))
            .fetch_one(&mut db)
            .await?;
        assert_eq!(count, 0, "{table}");
    }
    let children: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM sessions WHERE session_kind = 'subagent'")
            .fetch_one(&mut db)
            .await?;
    assert_eq!(children, 0);
    sqlx::query("DROP TRIGGER fail_child_reservation")
        .execute(&mut db)
        .await?;
    let (first, second, third) = tokio::join!(
        store.review_delegated_plan_atomically(approve.clone()),
        store.review_delegated_plan_atomically(approve.clone()),
        store.review_delegated_plan_atomically(approve),
    );
    let first = first?;
    assert_eq!(first.state, DelegatedTaskPlanState::Approved);
    assert_eq!(first, second?);
    assert_eq!(first, third?);
    assert_eq!(
        store.list_task_events(&create.parent.task_id).await?.len(),
        2
    );
    let buckets: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM subagent_budget_reservations")
        .fetch_one(&mut db)
        .await?;
    assert_eq!(buckets, 6);
    let turn: String = sqlx::query_scalar("SELECT turn_id FROM tasks WHERE task_id = ?")
        .bind(first.child_id.unwrap().0.to_string())
        .fetch_one(&mut db)
        .await?;
    assert_eq!(Uuid::parse_str(&turn)?.get_version_num(), 4);
    Ok(())
}

#[tokio::test]
async fn v0273_claim_caps_running_slots() -> Result<()> {
    let (_temporary, store, _db, create) = active_parent().await?;
    approve_children(&store, &create, 3).await?;
    let claim = || ClaimChild {
        worker: Uuid::new_v4(),
        now: create.now,
        max_running: 2,
        lease_secs: 30,
    };
    let (first, second, third) = tokio::join!(
        store.claim_child(claim()),
        store.claim_child(claim()),
        store.claim_child(claim()),
    );
    let leases: Vec<_> = [first?, second?, third?].into_iter().flatten().collect();
    assert_eq!(leases.len(), 2);
    assert_ne!(leases[0].child_id, leases[1].child_id);
    assert_ne!(leases[0].session_id, leases[1].session_id);
    let mut stale = leases[0].clone();
    stale.generation -= 1;
    assert!(!store.renew_child(&stale, create.now, 30).await?);
    assert!(store.renew_child(&leases[0], create.now, 30).await?);
    Ok(())
}

#[tokio::test]
async fn v0273_recovery_matrix() -> Result<()> {
    let (_temporary, store, mut db, create) = active_parent().await?;
    approve_children(&store, &create, 1).await?;
    let mut claim = ClaimChild {
        worker: Uuid::new_v4(),
        now: create.now,
        max_running: 2,
        lease_secs: 30,
    };
    let first = store.claim_child(claim.clone()).await?.unwrap();
    claim.now += Duration::seconds(31);
    store.reconcile_children(claim.now, true, false, false).await?;
    let second = store.claim_child(claim.clone()).await?.unwrap();
    assert_eq!(first.child_id, second.child_id);
    assert_eq!(first.generation + 1, second.generation);
    let intent = DispatchIntent {
        lease: second.clone(),
        step: 1,
        now: claim.now,
        resources: SubagentResourceLimit {
            model_steps: 1,
            input_tokens: 1000,
            output_tokens: 250,
        },
    };
    assert!(store
        .commit_dispatch(DispatchIntent {
            lease: first,
            ..intent.clone()
        })
        .await
        .is_err());
    let (first, retry) = tokio::join!(
        store.commit_dispatch(intent.clone()),
        store.commit_dispatch(intent)
    );
    let outcomes = [first?, retry?];
    assert!(outcomes.contains(&DispatchCommit::Granted));
    assert!(outcomes.contains(&DispatchCommit::AlreadyCommitted));
    claim.now += Duration::seconds(31);
    store.reconcile_children(claim.now, true, false, false).await?;
    assert!(store.claim_child(claim.clone()).await?.is_none());
    let (state, lifecycle, used): (String, String, i64) = sqlx::query_as(
        "SELECT r.state, t.lifecycle_state, b.consumed FROM subagent_runs r
         JOIN tasks t ON t.task_id = r.child_task_id
         JOIN subagent_budget_reservations b ON b.child_task_id = t.task_id AND b.dimension = 'model_steps'",
    ).fetch_one(&mut db).await?;
    assert_eq!(
        (state.as_str(), lifecycle.as_str(), used),
        ("UNKNOWN", "FAILED", 1)
    );
    let state = store
        .finish_child(
            &second,
            ChildTerminal::Completed {
                summary: "late".into(),
                body: "late".into(),
                sources: Vec::new(),
                gaps: Vec::new(),
            },
            claim.now,
        )
        .await?;
    assert_eq!(state, SubagentState::Unknown);
    let results: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM subagent_results")
        .fetch_one(&mut db)
        .await?;
    assert_eq!(results, 0);
    Ok(())
}
