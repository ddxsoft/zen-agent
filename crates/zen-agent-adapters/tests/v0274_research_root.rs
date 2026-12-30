#[path = "support/v0273_subagents.rs"]
#[allow(dead_code)]
mod support;

use anyhow::Result;
use sqlx::{Connection, SqliteConnection};
use time::Duration;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{SubagentResourceLimit, TaskId};
use zen_agent_ports::{NewResearchRoot, SubagentRunStorePort};

#[tokio::test]
async fn research_migration_preserves_readonly_and_never_backfills_authority() -> Result<()> {
    let (temporary, store, mut db, parent) = support::active_parent().await?;
    support::approve_children(&store, &parent, 1).await?;
    drop(store);
    db.close().await?;
    let url = format!("sqlite://{}", temporary.path().join("runtime.sqlite").to_string_lossy().replace('\\', "/"));
    drop(SqliteRuntimeStateStore::connect(&url).await?);
    drop(SqliteRuntimeStateStore::connect(&url).await?);
    let mut db = SqliteConnection::connect(&url).await?;
    for table in ["delegation_roots", "delegated_research_credentials", "research_parent_evidence", "subagent_resume_requests"] {
        let exists: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?")
            .bind(table).fetch_one(&mut db).await?;
        assert_eq!(exists, 1, "{table}");
    }
    let roots: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM delegation_roots").fetch_one(&mut db).await?;
    assert_eq!(roots, 0);
    let preset: String = sqlx::query_scalar("SELECT preset FROM subagent_runs").fetch_one(&mut db).await?;
    assert_eq!(preset, "readonly");
    let evidence: Option<String> = sqlx::query_scalar("SELECT evidence_json FROM subagent_results LIMIT 1")
        .fetch_optional(&mut db).await?;
    assert!(evidence.is_none());
    Ok(())
}

#[tokio::test]
async fn root_is_idempotent_cannot_reopen_and_keeps_original_owner() -> Result<()> {
    let (_temporary, store, mut db, create) = support::active_parent().await?;
    let parent = create.parent.clone();
    let root = NewResearchRoot {
        model_profile_id: None,
        parent: parent.clone(),
        workspace_id: "workspace".into(),
        project_id: None,
        policy_digest: "fixture-policy".into(),
        web_config_digest: "fixture-web".into(),
        research_digest: "fixture-research".into(),
        deadline_us: (create.now + Duration::minutes(30)).unix_timestamp() * 1_000_000,
        parent_limit: SubagentResourceLimit { model_steps: 8, input_tokens: 8000, output_tokens: 2000 },
        now: create.now,
    };
    assert!(store.open_research_root(root.clone()).await.is_err(), "readonly parent cannot create research root");
    sqlx::query("UPDATE tasks SET subagent_preset='web_research' WHERE task_id=?")
        .bind(parent.task_id.0.to_string()).execute(&mut db).await?;
    let mut foreign = root.clone();
    foreign.parent.owner_id = Uuid::new_v4();
    assert!(store.open_research_root(foreign).await.is_err());
    store.open_research_root(root.clone()).await?;
    store.open_research_root(root.clone()).await?;
    let mut switched = root.clone();
    switched.model_profile_id = Some("other".into());
    assert_eq!(
        store.open_research_root(switched).await.unwrap_err().to_string(),
        "subagent.research_root_conflict"
    );
    let state = |id: &TaskId| id.0.to_string();
    let exists: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM delegation_roots WHERE root_task_id=? AND state='OPEN'")
        .bind(state(&parent.task_id)).fetch_one(&mut db).await?;
    assert_eq!(exists, 1);
    store.seal_research_root(&parent.task_id, create.now).await?;
    let value: String = sqlx::query_scalar("SELECT state FROM delegation_roots WHERE root_task_id=?")
        .bind(state(&parent.task_id)).fetch_one(&mut db).await?;
    assert_eq!(value, "SEALED");
    assert!(store.open_research_root(root.clone()).await.is_err());
    store.close_research_root(&parent.task_id, "subagent.parent_canceled", create.now).await?;
    let value: String = sqlx::query_scalar("SELECT state FROM delegation_roots WHERE root_task_id=?")
        .bind(state(&parent.task_id)).fetch_one(&mut db).await?;
    assert_eq!(value, "CLOSED");
    assert!(store.open_research_root(root).await.is_err());
    Ok(())
}

#[tokio::test]
async fn sealed_research_child_survives_parent_exit_but_not_revocation() -> Result<()> {
    check_sealed_research_child(false).await
}

#[tokio::test]
async fn disabling_only_research_revokes_queued_children_even_after_reenable() -> Result<()> {
    check_sealed_research_child(true).await
}

async fn check_sealed_research_child(disable_research: bool) -> Result<()> {
    use zen_agent_ports::ClaimChild;
    let (_temporary, store, mut db, create) = support::active_parent().await?;
    support::approve_children(&store, &create, 1).await?;
    let parent = create.parent.clone();
    let root_id = parent.task_id.0.to_string();
    sqlx::query("UPDATE tasks SET subagent_preset='web_research' WHERE task_id=?")
        .bind(&root_id).execute(&mut db).await?;
    store.open_research_root(NewResearchRoot {
        model_profile_id: None,
        parent: parent.clone(), workspace_id: "workspace".into(), project_id: None,
        policy_digest: "fixture-policy".into(), web_config_digest: "fixture-web".into(),
        research_digest: "fixture-research".into(),
        deadline_us: (create.now + Duration::minutes(30)).unix_timestamp() * 1_000_000,
        parent_limit: SubagentResourceLimit { model_steps: 8, input_tokens: 8000, output_tokens: 2000 },
        now: create.now,
    }).await?;
    // Seed the approved research edge directly; T03 will prove the actual W2 transaction.
    let (child, plan): (String, String) = sqlx::query_as(
        "SELECT r.child_task_id,p.plan_id FROM subagent_runs r JOIN delegated_task_plans p ON p.child_task_id=r.child_task_id"
    ).fetch_one(&mut db).await?;
    sqlx::query("UPDATE subagent_runs SET preset='web_research' WHERE child_task_id=?")
        .bind(&child).execute(&mut db).await?;
    sqlx::query("UPDATE task_graph_edges SET scope_json=json_set(scope_json,'$.preset','web_research') WHERE child_task_id=?")
        .bind(&child).execute(&mut db).await?;
    let credential = Uuid::new_v4().to_string();
    let at = create.now.format(&time::format_description::well_known::Rfc3339)?;
    sqlx::query("INSERT INTO delegated_research_credentials
        (credential_id,root_task_id,child_task_id,plan_id,workspace_id,owner_id,state,issued_at_us,expires_at_us,policy_digest,web_config_digest,scope_digest,include_domains_json,exclude_domains_json,created_at,updated_at)
        VALUES (?,?,?,?,?,?,'ACTIVE',?,?,'fixture-policy','fixture-web','scope','[]','[]',?,?)")
        .bind(&credential).bind(&root_id).bind(&child).bind(&plan).bind("workspace").bind(parent.owner_id.to_string())
        .bind(create.now.unix_timestamp()*1_000_000).bind((create.now+Duration::minutes(5)).unix_timestamp()*1_000_000)
        .bind(&at).bind(&at).execute(&mut db).await?;
    sqlx::query("UPDATE delegated_task_plans SET credential_id=? WHERE plan_id=?")
        .bind(&credential).bind(&plan).execute(&mut db).await?;
    store.seal_research_root(&parent.task_id, create.now).await?;
    sqlx::query("UPDATE tasks SET lifecycle_state='COMPLETED' WHERE task_id=?")
        .bind(&root_id).execute(&mut db).await?;
    if disable_research {
        store.reconcile_children(create.now, true, false, true).await?;
        assert_eq!(
            sqlx::query_as::<_, (String, String)>(
                "SELECT state, close_reason FROM delegation_roots WHERE root_task_id = ?",
            ).bind(&root_id).fetch_one(&mut db).await?,
            ("CLOSED".into(), "subagent.disabled".into()),
        );
        assert_eq!(
            sqlx::query_scalar::<_, String>(
                "SELECT state FROM delegated_research_credentials WHERE credential_id = ?",
            ).bind(&credential).fetch_one(&mut db).await?,
            "REVOKED",
        );
        store.reconcile_children(create.now, true, true, true).await?;
        assert!(store.claim_child(ClaimChild {
            worker: Uuid::new_v4(), now: create.now, max_running: 2, lease_secs: 30,
        }).await?.is_none());
        return Ok(());
    }
    store.reconcile_children(create.now, false, true, false).await?;
    let lease = store.claim_child(ClaimChild{worker:Uuid::new_v4(),now:create.now,max_running:2,lease_secs:30}).await?.expect("sealed root permits approved child");
    assert!(store.child_can_dispatch(&lease, create.now).await?);
    store.close_research_root(&parent.task_id, "subagent.parent_canceled", create.now).await?;
    assert!(!store.child_can_dispatch(&lease, create.now).await?);
    let status: String = sqlx::query_scalar("SELECT state FROM delegated_research_credentials WHERE credential_id=?")
        .bind(credential).fetch_one(&mut db).await?;
    assert_eq!(status, "REVOKED");
    Ok(())
}
