#[path = "support/v0273_subagents.rs"]
#[allow(dead_code)]
mod support;
use anyhow::Result;
use time::Duration;
use uuid::Uuid;
use zen_agent_domain::{DelegatedResearchScope, DelegatedTaskPlanDecision, DelegatedTaskPlanState, SubagentResourceLimit};
use zen_agent_ports::{
    ClaimChild, NewResearchRoot, ResearchCredentialCheck, SubagentRunStorePort, TaskDelegationPlanStorePort,
};

#[tokio::test]
async fn research_w2_is_the_only_credential_issuer_and_replay_is_idempotent() -> Result<()> {
    let (_temporary, store, mut db, mut request) = support::active_parent().await?;
    let root = request.parent.task_id.0.to_string();
    sqlx::query("UPDATE tasks SET subagent_preset='web_research' WHERE task_id=?")
        .bind(&root).execute(&mut db).await?;
    store.open_research_root(NewResearchRoot{
        model_profile_id: None,
        parent:request.parent.clone(),workspace_id:"workspace".into(),project_id:None,
        policy_digest:"fixture-policy".into(),web_config_digest:"fixture-web".into(),research_digest:"fixture-research".into(),
        deadline_us:(request.now+Duration::minutes(30)).unix_timestamp()*1_000_000,
        parent_limit:request.execution.parent_limit,now:request.now,
    }).await?;
    request.allowed_tools=vec!["native.web.search".into(),"native.web.fetch".into()];
    request.execution.child_limit=SubagentResourceLimit{model_steps:6,input_tokens:6000,output_tokens:1500};
    request.research=Some(DelegatedResearchScope{
        web_config_digest:"fixture-web".into(),research_digest:"fixture-research".into(),
        include_domains:vec!["Example.COM.".into()],exclude_domains:vec!["blocked.example.com".into()],
        allow_advanced:false,
    });
    request.task = "Check release notes\nUsing token=hide_this_token".into();
    request.context = "private context stays out of the event".into();
    let pending=store.create_delegated_plan_atomically(request.clone()).await?;
    let payload: String = sqlx::query_scalar(
        "SELECT payload_json FROM runtime_events WHERE event_kind='subagent.spawn.requested'"
    ).fetch_one(&mut db).await?;
    let event: serde_json::Value = serde_json::from_str(&payload)?;
    let preview = &event["operator_preview"];
    assert!(preview["task_summary"].as_str().unwrap().starts_with("Check release notes"));
    assert_eq!(preview["context_chars"], request.context.chars().count());
    assert_eq!(preview["child_wall_clock_secs"], request.execution.child_wall_clock_secs);
    assert_eq!(preview["expires_at_us"], pending.expires_at_us);
    assert_eq!(preview["research"]["include_domains"][0], "example.com");
    assert_eq!(preview["research"]["allow_advanced"], false);
    assert_eq!(preview["research"]["outbound"], serde_json::json!(["search_queries", "public_urls"]));
    assert_eq!(preview["research_budget"]["continuations"], 2);
    for forbidden in ["hide_this_token", "private context", "fixture-web", "fixture-research"] {
        assert!(!payload.contains(forbidden), "operator preview leaked {forbidden}");
    }
    assert_eq!(pending.state, DelegatedTaskPlanState::Drafted);
    assert!(pending.credential_id.is_none());
    for table in ["subagent_runs","delegated_research_credentials"] {
        let count:i64=sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table}")).fetch_one(&mut db).await?;
        assert_eq!(count,0);
    }
    let count:i64=sqlx::query_scalar("SELECT COUNT(*) FROM subagent_budget_reservations WHERE child_task_id IS NOT NULL").fetch_one(&mut db).await?;
    assert_eq!(count,0);
    let review=support::review_request(&request,pending.plan_id,DelegatedTaskPlanDecision::Approve);
    let first=store.review_delegated_plan_atomically(review.clone()).await?;
    assert_eq!(first.state,DelegatedTaskPlanState::Approved);
    assert!(first.credential_id.is_some());
    assert_eq!(store.review_delegated_plan_atomically(review).await?,first);
    request.research.as_mut().unwrap().include_domains = vec!["example.com".into()];
    assert_eq!(store.create_delegated_plan_atomically(request.clone()).await?,first);
    let mut changed = request.clone();
    changed.research.as_mut().unwrap().exclude_domains.clear();
    assert_eq!(
        store.create_delegated_plan_atomically(changed).await.unwrap_err().to_string(),
        "subagent.idempotency_conflict"
    );
    request.tool_call_id="second-research-child".into();
    let pending=store.create_delegated_plan_atomically(request.clone()).await?;
    let second=store.review_delegated_plan_atomically(support::review_request(&request,pending.plan_id,DelegatedTaskPlanDecision::Approve)).await?;
    assert_eq!(second.state,DelegatedTaskPlanState::Approved);
    assert_ne!(first.credential_id,second.credential_id);
    request.tool_call_id="third-research-child".into();
    assert!(store.create_delegated_plan_atomically(request.clone()).await.is_err());
    let count:i64=sqlx::query_scalar("SELECT COUNT(*) FROM delegated_research_credentials").fetch_one(&mut db).await?;
    assert_eq!(count,2);
    let one=store.claim_child(ClaimChild{worker:Uuid::new_v4(),now:request.now,max_running:2,lease_secs:30}).await?.unwrap();
    let two=store.claim_child(ClaimChild{worker:Uuid::new_v4(),now:request.now,max_running:2,lease_secs:30}).await?.unwrap();
    let good=ResearchCredentialCheck{
        policy_digest:"fixture-policy".into(),web_config_digest:"fixture-web".into(),
        domains:vec!["www.example.com".into()],advanced:false,now:request.now,
    };
    let scope=store.check_research_credential(&one,&good).await?;
    assert_eq!(scope.include_domains,vec!["example.com"]);
    let mut bad=good.clone();
    bad.domains=vec!["outside.net".into()];
    assert!(store.check_research_credential(&one,&bad).await.is_err());
    bad.domains=vec!["blocked.example.com".into()];
    assert!(store.check_research_credential(&one,&bad).await.is_err());
    bad=good.clone(); bad.advanced=true;
    assert!(store.check_research_credential(&one,&bad).await.is_err());
    bad=good.clone(); bad.web_config_digest="changed".into();
    assert!(store.check_research_credential(&one,&bad).await.is_err());
    let mut forged=one.clone(); forged.credential_id=two.credential_id;
    assert!(store.check_research_credential(&forged,&good).await.is_err());
    sqlx::query("UPDATE delegated_research_credentials SET expires_at_us=? WHERE credential_id=?")
        .bind(request.now.unix_timestamp()*1_000_000+1_000_000)
        .bind(two.credential_id.unwrap().to_string()).execute(&mut db).await?;
    let mut later=good.clone();
    later.now=request.now+Duration::seconds(2);
    assert!(store.check_research_credential(&two,&later).await.is_err());
    store.reconcile_children(later.now,true,true,false).await?;
    let state:String=sqlx::query_scalar("SELECT state FROM delegated_research_credentials WHERE credential_id=?")
        .bind(two.credential_id.unwrap().to_string()).fetch_one(&mut db).await?;
    assert_eq!(state,"EXPIRED");
    store.close_research_root(&request.parent.task_id,"subagent.parent_canceled",request.now).await?;
    assert!(store.check_research_credential(&one,&good).await.is_err());
    Ok(())
}
