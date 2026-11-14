use anyhow::Result;
use sqlx::sqlite::SqlitePoolOptions;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    ActorContext, ExecutionOrigin, OrgRole, TeamAuditEvent, TeamAuditQuery, TeamUser, UserId,
};
use zen_agent_ports::{TeamAuditPort, TeamIdentityStorePort};

#[tokio::test]
async fn atomic_audit_pagination_and_current_authority() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}?mode=rwc",
        temp.path().join("audit.db").display()
    );
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await?;
    let installed: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='team_audit_events' AND type='table')").fetch_one(&pool).await?;
    assert!(installed, "T3.1 audit ledger must be installed");
    let user = |role| TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        display_name: "not exported".into(),
        org_role: role,
        enabled: true,
    };
    let a = user(OrgRole::Member);
    let b = user(OrgRole::Member);
    let admin = user(OrgRole::Admin);
    for u in [&a, &b, &admin] {
        store.create_user(u).await?;
    }
    let actor = ActorContext::from_verified(&a, ExecutionOrigin::RemoteHttp);
    let admin_actor = ActorContext::from_verified(&admin, ExecutionOrigin::RemoteHttp);
    let before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM team_audit_events")
        .fetch_one(&pool)
        .await?;
    let mut tx = pool.begin().await?;
    sqlx::query("UPDATE team_users SET enabled=0 WHERE user_id=?")
        .bind(a.user_id.0.to_string())
        .execute(&mut *tx)
        .await?;
    let during: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM team_audit_events")
        .fetch_one(&mut *tx)
        .await?;
    assert_eq!(
        during,
        before + 1,
        "audit must be in the original transaction"
    );
    let rolled_back = TeamAuditEvent::new(Some(&actor), "operation.success")?;
    zen_agent_adapters::append_team_audit_in_tx(&mut tx, &rolled_back).await?;
    tx.rollback().await?;
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM team_audit_events")
            .fetch_one(&pool)
            .await?,
        before
    );
    let mut event = TeamAuditEvent::new(Some(&actor), "operation.denied")?;
    event.dedup_key = Some("request:stable:denied".into());
    event.execution_status = Some("denied".into());
    store.append_detached(&event).await?;
    event.event_id = uuid::Uuid::new_v4().to_string();
    store.append_detached(&event).await?;
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM team_audit_events WHERE dedup_key='request:stable:denied'"
        )
        .fetch_one(&pool)
        .await?,
        1
    );
    assert!(sqlx::query("UPDATE team_audit_events SET origin='system'")
        .execute(&pool)
        .await
        .is_err());
    assert!(sqlx::query("DELETE FROM team_audit_events")
        .execute(&pool)
        .await
        .is_err());
    sqlx::query("INSERT OR REPLACE INTO team_audit_events(event_id,occurred_at,origin,reason_code,dedup_key) VALUES(?,?,'system','overwritten',?)")
        .bind(&event.event_id).bind(&event.occurred_at).bind(&event.dedup_key).execute(&pool).await?;
    assert_eq!(
        sqlx::query_scalar::<_, String>(
            "SELECT reason_code FROM team_audit_events WHERE dedup_key='request:stable:denied'"
        )
        .fetch_one(&pool)
        .await?,
        "operation.denied"
    );
    let query = TeamAuditQuery {
        limit: Some(1),
        ..Default::default()
    }
    .bounded()?;
    let first = store.query_events(&actor, &query).await?;
    assert_eq!(first.events.len(), 1);
    let cursor = first.next_cursor.expect("two own events");
    let mut follow = query.clone();
    follow.cursor = Some(cursor);
    let own = store.query_events(&actor, &follow).await?;
    assert_eq!(own.events.len(), 1);
    assert!(own.events.iter().all(|e| e.actor_user_id.as_deref()
        == Some(&a.user_id.0.to_string())
        || e.on_behalf_of_user_id.as_deref() == Some(&a.user_id.0.to_string())));
    // New appends cannot move an existing page's high-water mark.
    store
        .append_detached(&TeamAuditEvent::new(Some(&actor), "later.event")?)
        .await?;
    assert!(store
        .query_events(&actor, &follow)
        .await?
        .next_cursor
        .is_none());
    let mut all = query.clone();
    all.limit = Some(500);
    assert!(store
        .query_events(&admin_actor, &all)
        .await?
        .events
        .iter()
        .any(|e| e.on_behalf_of_user_id.as_deref() == Some(&b.user_id.0.to_string())));
    sqlx::query("UPDATE team_users SET org_role='member' WHERE user_id=?")
        .bind(admin.user_id.0.to_string())
        .execute(&pool)
        .await?;
    assert!(store
        .query_events(&admin_actor, &all)
        .await?
        .events
        .iter()
        .all(
            |e| e.on_behalf_of_user_id.as_deref() == Some(&admin.user_id.0.to_string())
                || e.actor_user_id.as_deref() == Some(&admin.user_id.0.to_string())
        ));
    store.set_user_enabled(&a.user_id, false).await?;
    assert!(store.query_events(&actor, &follow).await.is_err());
    assert!(TeamAuditQuery {
        limit: Some(501),
        ..Default::default()
    }
    .bounded()
    .is_err());
    // A rejected, unregistered tool name is request text, not trusted metadata.
    let session = uuid::Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO sessions(session_id,owner_id,workspace_id,lifecycle_state,created_at,updated_at) VALUES(?,?,'w','ACTIVE',datetime('now'),datetime('now'))")
        .bind(&session).bind(b.user_id.0.to_string()).execute(&pool).await?;
    sqlx::query("INSERT INTO runtime_events(event_id,session_id,sequence_no,event_kind,payload_json,recorded_at) VALUES(?,?,1,'PolicyDecisionRecorded',?,datetime('now'))")
        .bind(uuid::Uuid::new_v4().to_string()).bind(&session).bind(serde_json::json!({"task_id":uuid::Uuid::new_v4().to_string(),"tool_name":"PRIVATE_UNREGISTERED_TOKEN","tool_source":"","outcome":"DENY","reason":"RAW_INPUT_SECRET"}).to_string()).execute(&pool).await?;
    let metadata: String = sqlx::query_scalar(
        "SELECT tool_name FROM team_audit_events WHERE session_id=? AND reason_code='tool.policy'",
    )
    .bind(&session)
    .fetch_one(&pool)
    .await?;
    assert_eq!(metadata, "unregistered");
    let audit_json:String=sqlx::query_scalar("SELECT json_group_array(json_object('tool',tool_name,'reason',reason_code)) FROM team_audit_events WHERE session_id=?").bind(&session).fetch_one(&pool).await?;
    assert!(
        !audit_json.contains("PRIVATE_UNREGISTERED_TOKEN")
            && !audit_json.contains("RAW_INPUT_SECRET")
    );
    pool.close().await;
    Ok(())
}

#[test]
fn csv_quotes_and_neutralizes_formulas() {
    use zen_agent_domain::team_audit_csv_cell as cell;
    assert_eq!(cell("a,\"b\"\nc"), "\"a,\"\"b\"\"\nc\"");
    for s in ["=1+1", "+SUM(1)", "-2", "@A1", "  =1", "\t1"] {
        assert!(cell(s).starts_with("\"'"));
    }
    assert_eq!(cell("normal"), "\"normal\"");
}

#[tokio::test]
async fn fenced_restart_marks_unfinished_intents_unknown_without_replay() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("runtime");
    let ttl = zen_agent_domain::ApprovalTtlPolicy::new(600, 28800, 86400)?;
    let store = SqliteRuntimeStateStore::connect_v0200_fenced(&root, ttl.clone()).await?;
    // Cross the fixed recovery page boundary, retaining one actual outcome.
    for index in 0..102 {
        let mut event = TeamAuditEvent::new(None, "repository.publish")?;
        let prefix = if index == 101 { "export" } else { "operation" };
        let key = format!("{prefix}:{}", event.event_id);
        event.dedup_key = Some(format!("{key}:intent"));
        event.execution_status = Some("intent".into());
        store.append_detached(&event).await?;
        if index == 0 {
            event.event_id = uuid::Uuid::new_v4().to_string();
            event.dedup_key = Some(format!("{key}:outcome"));
            event.execution_status = Some("completed".into());
            store.append_detached(&event).await?;
        }
    }
    drop(store);
    let store = SqliteRuntimeStateStore::connect_v0200_fenced(&root, ttl.clone()).await?;
    let url = format!("sqlite://{}", root.join("runtime-v0200.sqlite3").display());
    let pool = SqlitePoolOptions::new().max_connections(1).connect(&url).await?;
    let count = || sqlx::query_scalar::<_, i64>("SELECT count(*) FROM team_audit_events WHERE execution_status='needs_review' AND reason_code='team.audit.outcome_unknown'");
    assert_eq!(count().fetch_one(&pool).await?, 101);
    assert_eq!(sqlx::query_scalar::<_, i64>("SELECT count(*) FROM team_audit_events WHERE execution_status='completed'").fetch_one(&pool).await?, 1);
    assert_eq!(sqlx::query_scalar::<_, i64>("SELECT count(*) FROM team_audit_events WHERE execution_status='intent'").fetch_one(&pool).await?, 102);
    drop(store);
    let _reopened = SqliteRuntimeStateStore::connect_v0200_fenced(&root, ttl).await?;
    assert_eq!(count().fetch_one(&pool).await?, 101, "recovery is idempotent and never retries external writes");
    pool.close().await;
    Ok(())
}
