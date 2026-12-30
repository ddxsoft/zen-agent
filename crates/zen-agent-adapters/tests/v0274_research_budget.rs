#[path = "support/v0273_subagents.rs"]
#[allow(dead_code)]
mod support;
use anyhow::Result;
use time::Duration;
use uuid::Uuid;
use zen_agent_domain::{DelegatedResearchScope, DelegatedTaskPlanDecision, SubagentResourceLimit};
use zen_agent_ports::{ClaimChild, DispatchCommit, DispatchIntent, NewResearchRoot, ResearchRunCall,
    ResearchResumeLease, ResearchRunKey, ResearchRunStorePort, ResearchChildAuthority, SubagentRunStorePort,
    TaskDelegationPlanStorePort};

const ATTEMPT: SubagentResourceLimit = SubagentResourceLimit {
    model_steps: 1, input_tokens: 1000, output_tokens: 250,
};

fn parent_scope() -> DelegatedResearchScope {
    DelegatedResearchScope {
        web_config_digest: "fixture-web".into(),
        research_digest: "fixture-research".into(),
        include_domains: vec![], exclude_domains: vec![], allow_advanced: false,
    }
}

#[tokio::test]
async fn parent_and_child_use_one_ledger_and_replays_cannot_charge_twice() -> Result<()> {
    let (_temporary, store, mut db, mut request) = support::active_parent().await?;
    let root = request.parent.task_id.0.to_string();
    sqlx::query("UPDATE tasks SET subagent_preset='web_research' WHERE task_id=?")
        .bind(&root).execute(&mut db).await?;
    store.open_research_root(NewResearchRoot{
        model_profile_id: None,
        parent:request.parent.clone(), workspace_id:"workspace".into(), project_id:None,
        policy_digest:"fixture-policy".into(), web_config_digest:"fixture-web".into(),
        research_digest:"fixture-research".into(),
        deadline_us:(request.now+Duration::minutes(30)).unix_timestamp()*1_000_000,
        parent_limit:request.execution.parent_limit, now:request.now,
    }).await?;
    let parent = ResearchRunKey {
        workspace_id:"workspace".into(), owner_id:request.parent.owner_id.to_string(),
        session_id:request.parent.session_id.0.to_string(), task_id:root.clone(),
        turn_id:request.parent.turn_id.to_string(), child_authority:None, resume_lease:None,
    };
    store.start_research_run(&parent, request.now).await?;
    let mut changed = parent_scope();
    changed.research_digest = "another-route".into();
    let rejected = store.commit_parent_research_attempt(
        &parent, "first-attempt", request.now, "fixture-policy", &changed, ATTEMPT,
    ).await.unwrap_err();
    assert_eq!(rejected.to_string(), "subagent.research_scope_changed");
    let bound=store.commit_parent_research_attempt(&parent,"first-attempt",request.now,"fixture-policy",&parent_scope(), ATTEMPT).await?.unwrap();
    assert_eq!(bound.model_steps,1);
    assert_eq!(bound.input_tokens,1000);
    assert!(store.commit_parent_research_attempt(&parent,"first-attempt",request.now,"fixture-policy",&parent_scope(), ATTEMPT).await.is_err());
    assert_eq!(store.advance_research_model_step(&parent,request.now).await?,2);
    let used:i64=sqlx::query_scalar("SELECT consumed FROM subagent_budget_reservations WHERE root_task_id=? AND child_task_id IS NULL AND dimension='model_steps'")
        .bind(&root).fetch_one(&mut db).await?;
    assert_eq!(used,1);
    let check=|| Ok(request.now);
    store.reserve_research_run_call(&parent,"p-search",&ResearchRunCall::Search{query_count:2},&[1,1],request.now).await?;
    assert!(store.commit_research_run_part(&parent,"p-search",0,&check).await?);
    assert!(!store.commit_research_run_part(&parent,"p-search",0,&check).await?);
    store.release_research_run_call(&parent,"p-search").await?;
    assert!(store.reserve_research_run_call(&parent,"p-search-again",&ResearchRunCall::Search{query_count:1},&[1],request.now).await.is_err());
    let web:i64=sqlx::query_scalar("SELECT consumed FROM subagent_budget_reservations WHERE root_task_id=? AND child_task_id IS NULL AND dimension='web_units'")
        .bind(&root).fetch_one(&mut db).await?;
    assert_eq!(web,1);

    request.allowed_tools=vec!["native.web.search".into(),"native.web.fetch".into()];
    request.execution.child_limit=SubagentResourceLimit{model_steps:6,input_tokens:6000,output_tokens:1500};
    request.research=Some(DelegatedResearchScope{
        web_config_digest:"fixture-web".into(),research_digest:"fixture-research".into(),
        include_domains:vec!["example.com".into()],exclude_domains:vec![],allow_advanced:false,
    });
    let scope = request.research.as_mut().unwrap();
    scope.include_domains.push("example.org".into());
    scope.exclude_domains = vec!["a.example.com".into(), "b.example.org".into()];
    let pending=store.create_delegated_plan_atomically(request.clone()).await?;
    let mut replay = request.clone();
    let scope = replay.research.as_mut().unwrap();
    scope.include_domains.reverse();
    scope.exclude_domains.reverse();
    let same = store.create_delegated_plan_atomically(replay.clone()).await?;
    assert_eq!(pending.plan_id, same.plan_id);
    replay.research.as_mut().unwrap().exclude_domains.pop();
    let conflict = store.create_delegated_plan_atomically(replay).await.unwrap_err();
    assert_eq!(conflict.to_string(), "subagent.idempotency_conflict");
    store.review_delegated_plan_atomically(support::review_request(&request,pending.plan_id,DelegatedTaskPlanDecision::Approve)).await?;
    let lease=store.claim_child(ClaimChild{worker:Uuid::new_v4(),now:request.now,max_running:2,lease_secs:30}).await?.unwrap();
    let child=ResearchRunKey{
        workspace_id:"workspace".into(),owner_id:lease.owner_id.to_string(),session_id:lease.session_id.0.to_string(),
        task_id:lease.child_id.0.to_string(),turn_id:lease.turn_id.to_string(),
        child_authority:Some(ResearchChildAuthority::from_lease(&lease)?),
        resume_lease:None,
    };
    let mut unbound=child.clone(); unbound.child_authority=None;
    assert!(store.start_research_run(&unbound,request.now).await.is_err());
    store.start_research_run(&child,request.now).await?;
    let intent=DispatchIntent{lease:lease.clone(),step:1,resources:SubagentResourceLimit{model_steps:1,input_tokens:1000,output_tokens:250},now:request.now};
    assert_eq!(store.commit_dispatch(intent.clone()).await?,DispatchCommit::Granted);
    assert_eq!(store.commit_dispatch(intent).await?,DispatchCommit::AlreadyCommitted);
    assert!(store.advance_research_model_step(&child,request.now).await.is_err());
    assert_eq!(store.get_research_run(&child).await?.unwrap().model_steps_used,1);
    assert!(store.reserve_research_run_call(&child,"too-many",&ResearchRunCall::Search{query_count:2},&[2,2],request.now).await.is_err());
    store.reserve_research_run_call(&child,"child-search",&ResearchRunCall::Search{query_count:2},&[2,1],request.now).await?;
    assert!(store.commit_research_run_part(&child,"child-search",0,&check).await?);
    assert!(!store.commit_research_run_part(&child,"child-search",0,&check).await?);
    let mut stale=child.clone(); stale.child_authority.as_mut().unwrap().generation+=1;
    assert!(store.commit_research_run_part(&stale,"child-search",1,&check).await.is_err());
    store.close_research_root(&request.parent.task_id,"subagent.parent_canceled",request.now).await?;
    assert!(store.commit_research_run_part(&child,"child-search",1,&check).await.is_err());
    let consumed:i64=sqlx::query_scalar("SELECT consumed FROM subagent_budget_reservations WHERE child_task_id=? AND dimension='web_units'")
        .bind(&child.task_id).fetch_one(&mut db).await?;
    assert_eq!(consumed,2);
    let parent_state:String=sqlx::query_scalar("SELECT state FROM subagent_budget_reservations WHERE root_task_id=? AND child_task_id IS NULL AND dimension='web_units'")
        .bind(&root).fetch_one(&mut db).await?;
    assert_eq!(parent_state,"RELEASED");
    let reserved:i64=sqlx::query_scalar("SELECT COUNT(*) FROM research_run_parts WHERE task_id=? AND state='reserved'")
        .bind(&child.task_id).fetch_one(&mut db).await?;
    assert_eq!(reserved,0);
    let bad:i64=sqlx::query_scalar("SELECT COUNT(*) FROM subagent_budget_reservations WHERE consumed<0 OR consumed>reserved")
        .fetch_one(&mut db).await?;
    assert_eq!(bad,0);
    Ok(())
}

#[tokio::test]
async fn resumed_parent_uses_original_remainder_and_old_task_cannot_charge() -> Result<()> {
    let (_temporary,store,mut db,request)=support::active_parent().await?;
    let root=request.parent.task_id.0.to_string();
    sqlx::query("UPDATE tasks SET subagent_preset='web_research' WHERE task_id=?")
        .bind(&root).execute(&mut db).await?;
    store.open_research_root(NewResearchRoot{
        model_profile_id: None,
        parent:request.parent.clone(),workspace_id:"workspace".into(),project_id:None,
        policy_digest:"fixture-policy".into(),web_config_digest:"fixture-web".into(),research_digest:"fixture-research".into(),
        deadline_us:(request.now+Duration::minutes(30)).unix_timestamp()*1_000_000,
        parent_limit:request.execution.parent_limit,now:request.now,
    }).await?;
    let initial=ResearchRunKey{workspace_id:"workspace".into(),owner_id:request.parent.owner_id.to_string(),
        session_id:request.parent.session_id.0.to_string(),task_id:root.clone(),turn_id:request.parent.turn_id.to_string(),child_authority:None,resume_lease:None};
    store.start_research_run(&initial,request.now).await?;
    for i in 0..7 { store.commit_parent_research_attempt(&initial,&format!("initial-{i}"),request.now,"fixture-policy",&parent_scope(), ATTEMPT).await?; }
    store.seal_research_root(&request.parent.task_id,request.now).await?;
    // Seed a claimed merge task to exercise only the budget linkage; T08 owns
    // transactional terminal-barrier/claim creation.
    let mut resume=initial.clone(); resume.task_id=Uuid::new_v4().to_string(); resume.turn_id=Uuid::new_v4().to_string();
    sqlx::query("UPDATE tasks SET lifecycle_state='COMPLETED' WHERE task_id=?").bind(&root).execute(&mut db).await?;
    let at=request.now.format(&time::format_description::well_known::Rfc3339)?;
    sqlx::query("INSERT INTO tasks(task_id,session_id,turn_id,workspace_id,input_text,lifecycle_state,created_at,updated_at,subagent_preset,resumed_from_task_id)
        VALUES(?,?,?,'workspace','merge','EXECUTING',?,?,'web_research',?)")
        .bind(&resume.task_id).bind(&resume.session_id).bind(&resume.turn_id).bind(&at).bind(&at).bind(&root).execute(&mut db).await?;
    sqlx::query("UPDATE delegation_roots SET state='MERGING',merge_task_id=? WHERE root_task_id=?")
        .bind(&resume.task_id).bind(&root).execute(&mut db).await?;
    let worker = Uuid::new_v4();
    let resume_id = Uuid::new_v4();
    let lease_until = (request.now + Duration::seconds(30)).unix_timestamp() * 1_000_000;
    sqlx::query("UPDATE tasks SET claimed_by=?,lease_generation=1,lease_until_us=? WHERE task_id=?")
        .bind(worker.to_string()).bind(lease_until).bind(&resume.task_id).execute(&mut db).await?;
    sqlx::query("INSERT INTO subagent_resume_requests (resume_id,root_task_id,session_id,resume_task_id,state,
        lease_generation,lease_until_us,attempts,next_attempt_us,created_at,updated_at,worker_id)
        VALUES (?,?,?,?,'STARTED',1,?,1,?,?,?,?)")
        .bind(resume_id.to_string()).bind(&root).bind(&resume.session_id).bind(&resume.task_id)
        .bind(lease_until).bind(request.now.unix_timestamp()*1_000_000).bind(&at).bind(&at).bind(worker.to_string())
        .execute(&mut db).await?;
    resume.resume_lease = Some(ResearchResumeLease {
        model_profile_id: None,
        resume_id,
        root_task_id: request.parent.task_id.clone(),
        task_id: zen_agent_domain::TaskId(Uuid::parse_str(&resume.task_id)?),
        turn_id: Uuid::parse_str(&resume.turn_id)?,
        session_id: request.parent.session_id.clone(),
        owner_id: request.parent.owner_id,
        worker,
        generation: 1,
        lease_until_us: lease_until,
    });
    store.start_research_run(&resume,request.now).await?;
    assert_eq!(store.advance_research_model_step(&resume,request.now).await?,8);
    assert!(store.commit_parent_research_attempt(&initial,"late-original",request.now,"fixture-policy",&parent_scope(), ATTEMPT).await.is_err());
    // A restarted worker may have a larger output cap than the original allocation.
    // Rejection must leave the last step and the same attempt ID available.
    for oversized in [
        SubagentResourceLimit { output_tokens: 500, ..ATTEMPT },
        SubagentResourceLimit { input_tokens: 1001, ..ATTEMPT },
    ] {
        let error = store.commit_parent_research_attempt(
            &resume, "merge-final", request.now, "fixture-policy", &parent_scope(), oversized,
        ).await.unwrap_err();
        assert_eq!(error.to_string(), "subagent.model_input_limit");
    }
    let dispatched: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM task_events WHERE task_id=? AND event_kind='subagent.dispatch.committed'",
    ).bind(&resume.task_id).fetch_one(&mut db).await?;
    assert_eq!(dispatched, 0);
    store.commit_parent_research_attempt(&resume,"merge-final",request.now,"fixture-policy",&parent_scope(), ATTEMPT).await?;
    assert!(store.commit_parent_research_attempt(&resume,"merge-over",request.now,"fixture-policy",&parent_scope(), ATTEMPT).await.is_err());
    let used:i64=sqlx::query_scalar("SELECT consumed FROM subagent_budget_reservations WHERE root_task_id=? AND child_task_id IS NULL AND dimension='model_steps'")
        .bind(&root).fetch_one(&mut db).await?;
    assert_eq!(used,8);
    Ok(())
}

#[tokio::test]
async fn concurrent_approval_can_only_allocate_one_final_child_share() -> Result<()> {
    let (temporary,store,mut db,mut request)=support::active_parent().await?;
    let root=request.parent.task_id.0.to_string();
    sqlx::query("UPDATE tasks SET subagent_preset='web_research' WHERE task_id=?").bind(&root).execute(&mut db).await?;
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
    let mut pending=Vec::new();
    for i in 0..3 { request.tool_call_id=format!("race-{i}"); pending.push(store.create_delegated_plan_atomically(request.clone()).await?); }
    store.review_delegated_plan_atomically(support::review_request(&request,pending[0].plan_id.clone(),DelegatedTaskPlanDecision::Approve)).await?;
    let second=zen_agent_adapters::SqliteRuntimeStateStore::connect(&format!("sqlite://{}",temporary.path().join("runtime.sqlite").to_string_lossy().replace('\\',"/"))).await?;
    let a=support::review_request(&request,pending[1].plan_id.clone(),DelegatedTaskPlanDecision::Approve);
    let b=support::review_request(&request,pending[2].plan_id.clone(),DelegatedTaskPlanDecision::Approve);
    let (a,b)=tokio::join!(store.review_delegated_plan_atomically(a),second.review_delegated_plan_atomically(b));
    let winners=[a,b].into_iter().filter(|result|result.as_ref().is_ok_and(|receipt|receipt.child_id.is_some())).count();
    assert_eq!(winners,1);
    let rows:i64=sqlx::query_scalar("SELECT COUNT(*) FROM subagent_runs WHERE root_task_id=?").bind(&root).fetch_one(&mut db).await?;
    assert_eq!(rows,2);
    for (dimension,cap) in zen_agent_domain::ResearchBudget::ROOT.dimensions() {
        let allocated:i64=sqlx::query_scalar("SELECT SUM(CASE state WHEN 'RELEASED' THEN consumed ELSE reserved END)
            FROM subagent_budget_reservations WHERE root_task_id=? AND dimension=?")
            .bind(&root).bind(dimension).fetch_one(&mut db).await?;
        assert_eq!(allocated,i64::from(cap));
    }
    Ok(())
}
