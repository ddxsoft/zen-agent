use anyhow::Result;
use std::path::PathBuf;
use std::sync::Arc;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::{RevocationNotice, RuntimeEventNotice, SqliteRuntimeStateStore};
use zen_agent_domain::{
    ActorContext, ApprovalTtlPolicy, ExecutionOrigin, OrgRole, RuntimeEventId, RuntimeEventKind,
    RuntimeEventRecord, SessionId, SessionLifecycleState, SessionRecord, TaskEventId,
    TaskEventKind, TaskEventRecord, TaskId, TaskLifecycleState, TaskRecord, TeamUser, UserId,
};
use zen_agent_ports::{
    RuntimeEventStorePort, SessionStorePort, TaskEventStorePort, TaskStorePort,
    TeamIdentityStorePort, TeamLoginStorePort, WorkspaceStorePort,
};

fn make_session(
    session_id: SessionId,
    workspace_id: String,
    owner_id: UserId,
    now: OffsetDateTime,
) -> SessionRecord {
    SessionRecord {
        owner_id,
        project_id: None,
        repository_binding_id: None,
        repository_binding_version: None,
        base_sha: None,
        head_branch: None,
        session_id,
        workspace_id,
        authorization_root: PathBuf::from("/workspace"),
        working_directory: PathBuf::from("/workspace"),
        lifecycle_state: SessionLifecycleState::Idle,
        created_at: now,
        updated_at: now,
    }
}

#[tokio::test]
async fn fenced_and_standard_file_stores_use_wal_normal_and_multi_reader_pool() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let fenced_path = dir.path().join("fenced.sqlite3");
    let fenced = SqliteRuntimeStateStore::connect_v0200_fenced(
        &fenced_path,
        ApprovalTtlPolicy::new(300, 3600, 3600)?,
    )
    .await?;
    assert!(
        fenced.read_pool_max_connections() >= 4,
        "file-backed store must configure multi-connection WAL read pool, got {}",
        fenced.read_pool_max_connections()
    );

    let db_path = dir.path().join("standard.sqlite3");
    let url = format!("sqlite://{}?mode=rwc", db_path.display());
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    assert!(store.read_pool_max_connections() >= 4);

    // Verify WAL journal mode directly on both the fenced and standard database files.
    let actual_fenced_db = fenced_path.join("runtime-v0200.sqlite3");
    assert!(
        actual_fenced_db.is_file(),
        "expected fenced database file at {}",
        actual_fenced_db.display()
    );
    for path in [&actual_fenced_db, &db_path] {
        let inspect_pool = sqlx::SqlitePool::connect(&format!(
            "sqlite://{}?mode=ro",
            path.display()
        ))
        .await?;
        let mode: String = sqlx::query_scalar("PRAGMA journal_mode")
            .fetch_one(&inspect_pool)
            .await?;
        assert_eq!(
            mode.to_ascii_lowercase(),
            "wal",
            "expected WAL journal_mode for {}",
            path.display()
        );
    }
    Ok(())
}

#[tokio::test]
async fn concurrent_readers_and_writers_operate_without_sqlite_busy_or_n_plus_1() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let db_path = dir.path().join("concurrent.sqlite3");
    let url = format!("sqlite://{}?mode=rwc", db_path.display());
    let store = Arc::new(SqliteRuntimeStateStore::connect(&url).await?);

    let user = TeamUser {
        user_id: UserId(Uuid::new_v4()),
        display_name: "concurrent-member".to_owned(),
        org_role: OrgRole::Member,
        enabled: true,
    };
    store.create_user(&user).await?;
    let actor = ActorContext::from_verified(&user, ExecutionOrigin::RemoteHttp);

    // Seed default workspace once; subsequent owned_workspace_page calls take the read-only fast path.
    let first_page = store.owned_workspace_page(&actor, None, 20).await?;
    let default_ws = first_page.default_workspace_id.clone();

    // Seed 12 sessions with 2 tasks each to verify batched summarize_sessions_for_owner.
    let now = OffsetDateTime::now_utc();
    let mut session_ids = Vec::new();
    for idx in 0..12usize {
        let sid = SessionId(Uuid::new_v4());
        session_ids.push(sid.clone());
        store
            .create_session(make_session(
                sid.clone(),
                default_ws.0.clone(),
                user.user_id,
                now,
            ))
            .await?;
        for step in 0..2i64 {
            let tid = TaskId(Uuid::new_v4());
            let ts = now + time::Duration::seconds(step * 10);
            store
                .create_task(TaskRecord {
                    task_id: tid,
                    session_id: sid.clone(),
                    turn_id: format!("turn-{idx}-{step}"),
                    workspace_id: default_ws.0.clone(),
                    input_text: format!("session-{idx}-step-{step}"),
                    lifecycle_state: if step == 0 {
                        TaskLifecycleState::Queued
                    } else {
                        TaskLifecycleState::Completed
                    },
                    created_at: ts,
                    updated_at: ts,
                })
                .await?;
        }
    }

    let summaries = store
        .summarize_sessions_for_owner(&user.user_id, &session_ids, now)
        .await?;
    assert_eq!(summaries.len(), 12);
    for (idx, sid) in session_ids.iter().enumerate() {
        let meta = summaries.get(sid).expect("summary present");
        assert_eq!(meta.latest_task_state.as_deref(), Some("COMPLETED"));
        assert_eq!(
            meta.latest_task_input_text.as_deref(),
            Some(format!("session-{idx}-step-1").as_str())
        );
        assert_eq!(meta.pending_approval_count, 0);
    }

    // Run 20 concurrent read tasks alongside 10 concurrent write tasks.
    let mut handles = Vec::new();
    for _ in 0..20 {
        let s = store.clone();
        let a = actor.clone();
        let sids = session_ids.clone();
        let expected_ws = default_ws.clone();
        handles.push(tokio::spawn(async move {
            for _ in 0..5 {
                let page = s.owned_workspace_page(&a, None, 20).await?;
                assert_eq!(page.default_workspace_id, expected_ws);
                let batch = s
                    .summarize_sessions_for_owner(&a.user_id(), &sids, OffsetDateTime::now_utc())
                    .await?;
                assert_eq!(batch.len(), sids.len());
            }
            Ok::<_, anyhow::Error>(())
        }));
    }
    for i in 0..10i64 {
        let s = store.clone();
        let sid = session_ids[0].clone();
        handles.push(tokio::spawn(async move {
            s.append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: sid,
                sequence_no: i + 1,
                event_kind: RuntimeEventKind::UserPromptSubmitted,
                payload_json: format!(r#"{{"turn_id":"t-{i}"}}"#),
                recorded_at: OffsetDateTime::now_utc(),
            })
            .await?;
            Ok::<_, anyhow::Error>(())
        }));
    }
    for handle in handles {
        handle.await??;
    }
    Ok(())
}

#[tokio::test]
async fn revocation_and_runtime_event_broadcast_buses_fire_immediately_on_commit() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("bus.sqlite3").display()
    );
    let store = SqliteRuntimeStateStore::connect(&url).await?;

    let mut rev_rx = store.subscribe_revocations();
    let mut evt_rx = store.subscribe_runtime_events();

    let hash = "deadbeef".repeat(8);
    store.revoke_token(&hash, 1_700_000_000).await?;
    let rev = tokio::time::timeout(std::time::Duration::from_millis(200), rev_rx.recv()).await??;
    assert_eq!(rev, RevocationNotice::Token { token_hash: hash });

    let sid = SessionId(Uuid::new_v4());
    let now = OffsetDateTime::now_utc();
    store
        .create_session(make_session(
            sid.clone(),
            "default".to_owned(),
            UserId::local_single_user(),
            now,
        ))
        .await?;
    store
        .append_event(RuntimeEventRecord {
            event_id: RuntimeEventId(Uuid::new_v4()),
            session_id: sid.clone(),
            sequence_no: 1,
            event_kind: RuntimeEventKind::SessionStarted,
            payload_json: "{}".to_owned(),
            recorded_at: now,
        })
        .await?;
    let notice =
        tokio::time::timeout(std::time::Duration::from_millis(200), evt_rx.recv()).await??;
    assert_eq!(notice, RuntimeEventNotice::Session(sid.clone()));

    let tid = TaskId(Uuid::new_v4());
    store
        .create_task(TaskRecord {
            task_id: tid.clone(),
            session_id: sid,
            turn_id: "turn-1".to_owned(),
            workspace_id: "default".to_owned(),
            input_text: "hello".to_owned(),
            lifecycle_state: TaskLifecycleState::Queued,
            created_at: now,
            updated_at: now,
        })
        .await?;
    store
        .append_task_event(TaskEventRecord {
            event_id: TaskEventId(Uuid::new_v4()),
            task_id: tid.clone(),
            sequence_no: 1,
            event_kind: TaskEventKind::TaskCreated,
            payload_json: "{}".to_owned(),
            recorded_at: now,
        })
        .await?;
    let task_notice =
        tokio::time::timeout(std::time::Duration::from_millis(200), evt_rx.recv()).await??;
    assert_eq!(task_notice, RuntimeEventNotice::Task(tid));

    Ok(())
}
