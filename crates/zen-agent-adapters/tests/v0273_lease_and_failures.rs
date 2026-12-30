#[path = "support/v0273_subagents.rs"]
mod support;
use anyhow::Result;
use sqlx::{sqlite::SqliteConnectOptions, Connection, SqliteConnection};
use support::{active_parent, approve_children, review_request, seed_parent_for_owner};
use time::Duration;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    DelegatedTaskPlanDecision, DelegatedTaskPlanState, OrgRole, ReserveUserTokensCommand,
    ReserveUserTokensOutcome, SubagentResourceLimit, SubagentState, TeamUser, UserId,
};
use zen_agent_ports::{
    BudgetLedgerPort, ChildTerminal, ClaimChild, DispatchCommit, DispatchIntent,
    SubagentRunStorePort, TaskDelegationPlanStorePort, TaskEventStorePort, TeamIdentityStorePort,
    TurnInteractionStorePort,
};

#[tokio::test]
async fn available_slots_favor_parents_without_running_children() -> Result<()> {
    let (_dir, store, mut db, first) = active_parent().await?;
    approve_children(&store, &first, 2).await?;
    let second = support::seed_parent(&mut db, first.now + Duration::seconds(1)).await?;
    approve_children(&store, &second, 1).await?;
    let claim = || ClaimChild {
        now: second.now, worker: Uuid::new_v4(), max_running: 2, lease_secs: 30,
    };
    assert_eq!(store.claim_child(claim()).await?.unwrap().parent_id, first.parent.task_id);
    assert_eq!(store.claim_child(claim()).await?.unwrap().parent_id, second.parent.task_id);
    Ok(())
}

#[tokio::test]
async fn waiting_one_lease_prevents_new_parents_from_starving_a_sibling() -> Result<()> {
    let (_dir, store, mut db, first) = active_parent().await?;
    approve_children(&store, &first, 2).await?;
    let claim = |seconds| ClaimChild {
        now: first.now + Duration::seconds(seconds),
        worker: Uuid::new_v4(),
        max_running: 2,
        lease_secs: 30,
    };
    let running = store.claim_child(claim(20)).await?.unwrap();
    let newer = support::seed_parent(&mut db, first.now + Duration::seconds(31)).await?;
    approve_children(&store, &newer, 1).await?;
    let aged = store.claim_child(claim(31)).await?.unwrap();
    assert_eq!(aged.parent_id, first.parent.task_id);
    assert_ne!(aged.child_id, running.child_id);
    Ok(())
}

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
    replay.now += Duration::seconds(1);
    replay.expires_at_us += 1_000_000;
    replay.execution.parent_deadline_us += 1_000_000;
    assert_eq!(
        store
            .create_delegated_plan_atomically(replay.clone())
            .await?,
        winner
    );
    replay.title = "Different replay text".into();
    assert_eq!(
        store.create_delegated_plan_atomically(replay.clone()).await.unwrap_err().to_string(),
        "subagent.idempotency_conflict"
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
async fn replay_checks_approved_content_and_unicode_limits() -> Result<()> {
    let (_temporary, store, _db, mut create) = active_parent().await?;
    create.title = "测".repeat(160);
    create.task = "试".repeat(4096);
    create.context = "🦀".repeat(8192);
    let pending = store.create_delegated_plan_atomically(create.clone()).await?;
    let approved = store.review_delegated_plan_atomically(review_request(
        &create, pending.plan_id, DelegatedTaskPlanDecision::Approve,
    )).await?;
    create.allowed_tools.reverse();
    assert_eq!(store.create_delegated_plan_atomically(create.clone()).await?, approved);
    for field in ["title", "task", "context", "allowed_tools", "policy"] {
        let mut changed = create.clone();
        match field {
            "title" => changed.title = "其他标题".into(),
            "task" => changed.task = "其他任务".into(),
            "context" => changed.context.clear(),
            "allowed_tools" => changed.allowed_tools.push("native.fs.glob".into()),
            _ => changed.execution.policy_digest = "other-policy".into(),
        }
        assert_eq!(
            store.create_delegated_plan_atomically(changed).await.unwrap_err().to_string(),
            "subagent.idempotency_conflict", "{field}"
        );
    }
    for field in ["title", "task", "context"] {
        let mut too_long = create.clone();
        too_long.tool_call_id = field.into();
        match field {
            "title" => too_long.title.push('字'),
            "task" => too_long.task.push('字'),
            _ => too_long.context.push('字'),
        }
        assert_eq!(
            store.create_delegated_plan_atomically(too_long).await.unwrap_err().to_string(),
            "subagent.invalid_plan", "{field}"
        );
    }
    assert_eq!(store.list_subagents(&create.parent).await?.used_slots, 1);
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
async fn v0273_restart_fences_readonly_leases_before_expiry() -> Result<()> {
    for readonly_enabled in [false, true] {
        let (_temporary, store, mut db, create) = active_parent().await?;
        approve_children(&store, &create, 2).await?;
        let claim = ClaimChild {
            worker: Uuid::new_v4(),
            now: create.now,
            max_running: 2,
            lease_secs: 30,
        };
        let dispatched = store.claim_child(claim.clone()).await?.unwrap();
        let cancelled = store.claim_child(claim.clone()).await?.unwrap();
        store.commit_dispatch(DispatchIntent {
            lease: dispatched.clone(),
            step: 1,
            now: create.now,
            resources: SubagentResourceLimit {
                model_steps: 1,
                input_tokens: 1000,
                output_tokens: 250,
            },
        }).await?;
        assert_eq!(
            store.cancel_subagent(&create.parent, &cancelled.child_id, create.now).await?,
            SubagentState::Cancelling,
        );

        let restart = create.now + Duration::seconds(1);
        store.reconcile_children(restart, readonly_enabled, false, true).await?;
        for (id, expected, consumed) in [
            (dispatched.child_id, "UNKNOWN", 1),
            (cancelled.child_id, "CANCELED", 0),
        ] {
            let stored: (String, Option<i64>, String, i64) = sqlx::query_as(
                "SELECT r.state, t.lease_until_us, b.state, b.consumed
                 FROM subagent_runs r JOIN tasks t ON t.task_id = r.child_task_id
                 JOIN subagent_budget_reservations b ON b.child_task_id = t.task_id
                 WHERE t.task_id = ? AND b.dimension = 'model_steps'",
            ).bind(id.0.to_string()).fetch_one(&mut db).await?;
            assert_eq!(stored, (expected.into(), None, "RELEASED".into(), consumed));
        }
        assert!(store.claim_child(ClaimChild { now: restart, ..claim }).await?.is_none());
    }
    Ok(())
}

#[tokio::test]
async fn v0273_plan_mode_blocks_pending_readonly_approval() -> Result<()> {
    let (_temporary, store, mut db, create) = active_parent().await?;
    let draft = store.create_delegated_plan_atomically(create.clone()).await?;
    store.set_plan_mode(&create.parent.session_id, true).await?;
    let decision = store.review_delegated_plan_atomically(review_request(
        &create,
        draft.plan_id,
        DelegatedTaskPlanDecision::Approve,
    )).await?;
    assert_eq!(decision.state, DelegatedTaskPlanState::Rejected);
    assert_eq!(decision.reason_code.as_deref(), Some("subagent.plan_mode_active"));
    assert!(decision.child_id.is_none());
    let counts: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM subagent_runs),
                (SELECT COUNT(*) FROM subagent_budget_reservations)",
    ).fetch_one(&mut db).await?;
    assert_eq!(counts, (0, 0));
    Ok(())
}

#[tokio::test]
async fn v0273_team_approval_and_model_admission_share_quota() -> Result<()> {
    let (_temporary, store, mut db, local) = active_parent().await?;
    let user_id = UserId(Uuid::new_v4());
    store.create_user(&TeamUser {
        user_id,
        display_name: "readonly quota tester".into(),
        org_role: OrgRole::Member,
        enabled: true,
    }).await?;
    let owner = user_id.0.to_string();
    let create = seed_parent_for_owner(&mut db, local.now, user_id.0).await?;
    sqlx::query("UPDATE team_users SET daily_token_quota = 14999 WHERE user_id = ?")
        .bind(&owner).execute(&mut db).await?;
    let first = store.create_delegated_plan_atomically(create.clone()).await?;
    let review = |id| review_request(&create, id, DelegatedTaskPlanDecision::Approve);
    let rejected = store.review_delegated_plan_atomically(review(first.plan_id)).await?;
    assert_eq!(rejected.state, DelegatedTaskPlanState::Rejected);
    assert!(rejected.child_id.is_none());

    sqlx::query("UPDATE team_users SET daily_token_quota = 16000 WHERE user_id = ?")
        .bind(&owner).execute(&mut db).await?;
    let reserve = |id: &str, amount| ReserveUserTokensCommand {
        user_id,
        attempt_id: id.into(),
        invocation_id: id.into(),
        estimate_tokens: amount,
        max_output_tokens: 0,
        now: create.now,
    };
    assert!(matches!(store.reserve_user_tokens_for_task(
        reserve("parent-before-approval", 800), &create.parent.task_id,
    ).await?, ReserveUserTokensOutcome::Reserved { .. }));

    let mut next = create.clone();
    next.tool_call_id = "quota-race".into();
    let draft = store.create_delegated_plan_atomically(next).await?;
    let (approved, ordinary) = tokio::join!(
        store.review_delegated_plan_atomically(review(draft.plan_id)),
        store.reserve_user_tokens(reserve("ordinary-racer", 1001)),
    );
    let approved = approved?;
    let ordinary = ordinary?;
    assert_ne!(
        approved.state == DelegatedTaskPlanState::Approved,
        matches!(ordinary, ReserveUserTokensOutcome::Reserved { .. }),
    );

    let child_id = if let Some(child_id) = approved.child_id {
        child_id
    } else {
        store.release_user_tokens("ordinary-racer", "admission_cancelled").await?;
        let mut next = create.clone();
        next.tool_call_id = "quota-retry".into();
        let draft = store.create_delegated_plan_atomically(next).await?;
        store.review_delegated_plan_atomically(review(draft.plan_id)).await?.child_id.unwrap()
    };
    assert!(matches!(store.reserve_user_tokens(reserve("ordinary-at-limit", 1000)).await?,
        ReserveUserTokensOutcome::Reserved { .. }));
    assert_eq!(store.reserve_user_tokens(reserve("ordinary-denied", 1)).await?,
        ReserveUserTokensOutcome::QuotaExceeded);
    let lease = store.claim_child(ClaimChild {
        worker: Uuid::new_v4(), now: create.now, max_running: 1, lease_secs: 30,
    }).await?.unwrap();
    assert_eq!(lease.child_id, child_id);
    assert!(matches!(store.reserve_user_tokens_for_task(
        reserve("approved-child", 700), &child_id,
    ).await?, ReserveUserTokensOutcome::Reserved { .. }));
    assert_eq!(store.commit_dispatch(DispatchIntent {
        lease: lease.clone(), step: 1, now: create.now,
        resources: SubagentResourceLimit { model_steps: 1, input_tokens: 1000, output_tokens: 250 },
    }).await?, DispatchCommit::Granted);
    assert_eq!(store.reserve_user_tokens(reserve("ordinary-after-dispatch", 1)).await?,
        ReserveUserTokensOutcome::QuotaExceeded);
    assert_eq!(store.cancel_subagent(&create.parent, &child_id, create.now).await?,
        SubagentState::Cancelling);
    assert_eq!(store.reserve_user_tokens(reserve("ordinary-during-cancel", 1)).await?,
        ReserveUserTokensOutcome::QuotaExceeded);
    assert_eq!(store.finish_child(&lease, ChildTerminal::Canceled, create.now).await?,
        SubagentState::Canceled);
    assert!(matches!(store.reserve_user_tokens(reserve("ordinary-after-cancel", 4300)).await?,
        ReserveUserTokensOutcome::Reserved { .. }));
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
