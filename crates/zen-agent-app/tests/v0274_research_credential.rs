use anyhow::Result;
use sqlx::{sqlite::SqliteConnectOptions, Connection, SqliteConnection};
use time::Duration;
use zen_agent_adapters::{migrate_approval_authority_v0200, SqliteRuntimeStateStore};
use zen_agent_domain::{ApprovalTtlPolicy, DelegatedResearchScope, DelegatedTaskPlanDecision, SubagentResourceLimit};
use zen_agent_ports::{NewResearchRoot, SubagentRunStorePort, TaskDelegationPlanStorePort};

#[path = "../../zen-agent-adapters/tests/support/v0273_subagents.rs"]
#[allow(dead_code)]
mod support;

#[tokio::test]
async fn operator_cannot_approve_research_when_pilot_disabled() -> Result<()> {
    let temporary = tempfile::tempdir()?;
    let database = temporary.path().join("runtime.sqlite");
    let fenced = migrate_approval_authority_v0200(&database).await?;
    let store = SqliteRuntimeStateStore::connect_v0200_fenced(
        &database, ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
    ).await?;
    let app = zen_agent_app::RuntimeBuilder::sqlite_defaults()
        .with_sqlite_runtime_state_store(store.clone())
        .with_workspace_root(temporary.path().to_path_buf())
        .build().await?;
    let mut db=SqliteConnection::connect_with(&SqliteConnectOptions::new().filename(fenced.database_path)).await?;
    let mut request=support::seed_parent(&mut db,time::OffsetDateTime::now_utc()).await?;
    sqlx::query("UPDATE tasks SET subagent_preset='web_research' WHERE task_id=?")
        .bind(request.parent.task_id.0.to_string()).execute(&mut db).await?;
    store.open_research_root(NewResearchRoot{
        model_profile_id: None,
        parent:request.parent.clone(),workspace_id:"workspace".into(),project_id:None,
        policy_digest:"fixture-policy".into(),web_config_digest:"fixture-web".into(),research_digest:"fixture-research".into(),
        deadline_us:(request.now+Duration::minutes(30)).unix_timestamp()*1_000_000,
        parent_limit:request.execution.parent_limit,now:request.now,
    }).await?;
    request.allowed_tools=vec!["native.web.search".into(),"native.web.fetch".into()];
    request.execution.child_limit=SubagentResourceLimit{model_steps:6,input_tokens:6000,output_tokens:1500};
    request.research=Some(DelegatedResearchScope{web_config_digest:"fixture-web".into(),research_digest:"fixture-research".into(),
        include_domains:vec![],exclude_domains:vec![],allow_advanced:false});
    let draft=store.create_delegated_plan_atomically(request.clone()).await?;
    assert!(app.review_subagent_plan(support::review_request(&request,draft.plan_id,DelegatedTaskPlanDecision::Approve)).await.is_err());
    let count:i64=sqlx::query_scalar("SELECT COUNT(*) FROM delegated_research_credentials").fetch_one(&mut db).await?;
    assert_eq!(count,0);
    Ok(())
}
