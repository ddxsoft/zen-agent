#[path = "support/v0273_subagents.rs"]
#[allow(dead_code)]
mod support;

use anyhow::Result;
use sqlx::SqliteConnection;
use time::Duration;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{DelegatedResearchScope, DelegatedTaskPlanDecision, SubagentResourceLimit};
use zen_agent_ports::{
    ChildLease, ChildTerminal, ClaimChild, ClaimResearchResume, CreateDelegatedPlan,
    NewResearchRoot, ResearchRunKey, ResearchRunStorePort, SubagentRunStorePort,
    TaskDelegationPlanStorePort,
};

const ATTEMPT: SubagentResourceLimit = SubagentResourceLimit {
    model_steps: 1, input_tokens: 1000, output_tokens: 250,
};

async fn root_with_children(
    count: usize,
) -> Result<(
    tempfile::TempDir,
    SqliteRuntimeStateStore,
    SqliteConnection,
    CreateDelegatedPlan,
    Vec<ChildLease>,
)> {
    let (temporary, store, mut db, mut request) = support::active_parent().await?;
    sqlx::query("UPDATE tasks SET subagent_preset='web_research' WHERE task_id=?")
        .bind(request.parent.task_id.0.to_string())
        .execute(&mut db)
        .await?;
    store
        .open_research_root(NewResearchRoot {
            model_profile_id: None,
            parent: request.parent.clone(),
            workspace_id: "workspace".into(),
            project_id: None,
            policy_digest: "fixture-policy".into(),
            web_config_digest: "fixture-web".into(),
            research_digest: "fixture-research".into(),
            deadline_us: (request.now + Duration::minutes(30)).unix_timestamp() * 1_000_000,
            parent_limit: request.execution.parent_limit,
            now: request.now,
        })
        .await?;
    request.allowed_tools = vec!["native.web.search".into(), "native.web.fetch".into()];
    request.execution.child_limit = SubagentResourceLimit {
        model_steps: 6,
        input_tokens: 6000,
        output_tokens: 1500,
    };
    request.research = Some(DelegatedResearchScope {
        web_config_digest: "fixture-web".into(),
        research_digest: "fixture-research".into(),
        include_domains: Vec::new(),
        exclude_domains: Vec::new(),
        allow_advanced: false,
    });
    for child in 0..count {
        request.tool_call_id = format!("child-{child}");
        let proposal = store
            .create_delegated_plan_atomically(request.clone())
            .await?;
        let approved = store
            .review_delegated_plan_atomically(support::review_request(
                &request,
                proposal.plan_id,
                DelegatedTaskPlanDecision::Approve,
            ))
            .await?;
        assert!(approved.credential_id.is_some());
    }
    let claim = || ClaimChild {
        worker: Uuid::new_v4(),
        now: request.now,
        max_running: 2,
        lease_secs: 30,
    };
    let mut children = Vec::new();
    for _ in 0..count {
        children.push(
            store
                .claim_child(claim())
                .await?
                .expect("approved child should be queued"),
        );
    }
    Ok((temporary, store, db, request, children))
}

#[tokio::test]
async fn legacy_plans_cannot_target_managed_tasks_or_block_research_merge() -> Result<()> {
    use zen_agent_domain::{
        DelegatedTaskPlanId, DelegatedTaskPlanRecord, DelegatedTaskScope, SubagentPreset,
        TaskGraphPropagationPolicy,
    };

    let (_dir, store, mut db, request, children) = root_with_children(2).await?;
    let raw: String = sqlx::query_scalar("SELECT scope_json FROM delegated_task_plans LIMIT 1")
        .fetch_one(&mut db).await?;
    let mut scope: DelegatedTaskScope = serde_json::from_str(&raw)?;
    scope.preset = SubagentPreset::Legacy;
    scope.allowed_toolsets = vec!["core".into()];
    scope.allowed_tools.clear();
    scope.sandbox_capabilities = vec!["workspace_read".into()];
    scope.approval_posture = "parent_or_stricter".into();
    scope.budget_cap_units = 1;
    let draft = |parent| DelegatedTaskPlanRecord::new_draft(
        DelegatedTaskPlanId(Uuid::new_v4()), parent, scope.clone(),
        TaskGraphPropagationPolicy::NoAutoCancel, request.now,
    );
    let root = request.parent.task_id.clone();
    let old = draft(root.clone())?;
    for plan in [old.clone(), draft(children[0].child_id.clone())?] {
        let error = store.upsert_delegated_task_plan(plan).await.unwrap_err();
        assert_eq!(error.to_string(), "subagent.not_found_or_forbidden");
    }
    // Simulate a legacy draft left on a research root by a previous version.
    sqlx::query("INSERT INTO delegated_task_plans
        (plan_id,parent_task_id,scope_json,propagation_policy,state,review_reason,created_at)
        SELECT ?,parent_task_id,?,'no_auto_cancel','drafted','',created_at
        FROM delegated_task_plans WHERE request_key IS NOT NULL LIMIT 1")
        .bind(old.plan_id.0.to_string()).bind(serde_json::to_string(&old.scope)?)
        .execute(&mut db).await?;
    let error = store.approve_legacy_plan_atomically(&old.plan_id, "approve".into(), request.now)
        .await.unwrap_err();
    assert_eq!(error.to_string(), "subagent.not_found_or_forbidden");
    for child in children {
        store.finish_child(&child, ChildTerminal::Failed, request.now).await?;
    }
    sqlx::query("UPDATE tasks SET lifecycle_state='COMPLETED' WHERE task_id=?")
        .bind(root.0.to_string()).execute(&mut db).await?;
    store.reconcile_children(request.now, true, true, false).await?;
    let resume = store.claim_research_resume(ClaimResearchResume {
        worker: Uuid::new_v4(), now: request.now, lease_secs: 30,
    }).await?.expect("an old legacy draft cannot block a ready merge");
    let error = store.upsert_delegated_task_plan(draft(resume.task_id)?).await.unwrap_err();
    assert_eq!(error.to_string(), "subagent.not_found_or_forbidden");
    Ok(())
}

#[tokio::test]
async fn resume_renewal_fences_stale_workers_and_never_extends_the_root() -> Result<()> {
    let (_dir, store, mut db, request, children) = root_with_children(2).await?;
    for child in children {
        store.finish_child(&child, ChildTerminal::Failed, request.now).await?;
    }
    sqlx::query("UPDATE tasks SET lifecycle_state='COMPLETED' WHERE task_id=?")
        .bind(request.parent.task_id.0.to_string()).execute(&mut db).await?;
    store.reconcile_children(request.now, true, true, false).await?;
    let lease = store.claim_research_resume(ClaimResearchResume {
        worker: Uuid::new_v4(), now: request.now, lease_secs: 30,
    }).await?.unwrap();
    let key = ResearchRunKey {
        workspace_id: "workspace".into(), owner_id: lease.owner_id.to_string(),
        session_id: lease.session_id.0.to_string(), task_id: lease.task_id.0.to_string(),
        turn_id: lease.turn_id.to_string(), child_authority: None, resume_lease: Some(lease.clone()),
    };
    let mut stale = key.clone();
    stale.resume_lease.as_mut().unwrap().generation += 1;
    let at = |seconds| request.now + Duration::seconds(seconds);
    assert!(store.renew_research_resume(&stale, at(15), 30).await?.is_none());
    let until = store.renew_research_resume(&key, at(15), 30).await?.unwrap();
    assert_eq!(until, at(45).unix_timestamp() * 1_000_000);
    store.reconcile_children(at(31), true, true, false).await?;
    store.start_research_run(&key, at(31)).await?;
    let cutoff = at(42).unix_timestamp() * 1_000_000;
    sqlx::query("UPDATE delegation_roots SET deadline_us=?").bind(cutoff).execute(&mut db).await?;
    assert_eq!(store.renew_research_resume(&key, at(32), 30).await?, Some(cutoff));
    assert!(store.renew_research_resume(&key, at(42), 30).await?.is_none());
    Ok(())
}

#[tokio::test]
async fn the_active_parent_can_claim_merge_only_after_all_children_are_terminal() -> Result<()> {
    let (_directory, store, mut db, request, children) = root_with_children(2).await?;
    let [first, second]: [ChildLease; 2] = children.try_into().unwrap();
    store
        .finish_child(&first, ChildTerminal::Failed, request.now)
        .await?;
    store
        .reconcile_children(request.now, true, true, false)
        .await?;
    assert!(
        !store
            .claim_foreground_research_merge(&request.parent, request.now)
            .await?
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM subagent_resume_requests")
            .fetch_one(&mut db)
            .await?,
        0
    );

    store
        .finish_child(&second, ChildTerminal::Failed, request.now)
        .await?;
    sqlx::query("UPDATE delegated_task_plans SET state='drafted' WHERE child_task_id=?")
        .bind(second.child_id.0.to_string())
        .execute(&mut db)
        .await?;
    assert!(
        !store
            .claim_foreground_research_merge(&request.parent, request.now)
            .await?
    );
    sqlx::query("UPDATE delegated_task_plans SET state='approved' WHERE child_task_id=?")
        .bind(second.child_id.0.to_string())
        .execute(&mut db)
        .await?;
    let mut foreign = request.parent.clone();
    foreign.turn_id = Uuid::new_v4();
    assert!(
        !store
            .claim_foreground_research_merge(&foreign, request.now)
            .await?
    );
    assert!(
        store
            .claim_foreground_research_merge(&request.parent, request.now)
            .await?
    );
    assert!(
        store
            .claim_foreground_research_merge(&request.parent, request.now)
            .await?
    );
    store
        .reconcile_children(request.now, true, true, false)
        .await?;
    let state: (String, Option<String>) =
        sqlx::query_as("SELECT state, merge_task_id FROM delegation_roots")
            .fetch_one(&mut db)
            .await?;
    assert_eq!(
        state,
        ("MERGING".into(), Some(request.parent.task_id.0.to_string()))
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM subagent_resume_requests")
            .fetch_one(&mut db)
            .await?,
        0
    );
    Ok(())
}

#[tokio::test]
async fn a_departed_parent_gets_one_durable_resume_after_the_last_child() -> Result<()> {
    let (_directory, store, mut db, request, children) = root_with_children(2).await?;
    let [first, second]: [ChildLease; 2] = children.try_into().unwrap();
    sqlx::query("UPDATE tasks SET lifecycle_state='COMPLETED' WHERE task_id=?")
        .bind(request.parent.task_id.0.to_string())
        .execute(&mut db)
        .await?;
    store
        .finish_child(&first, ChildTerminal::Failed, request.now)
        .await?;
    store
        .reconcile_children(request.now, true, true, false)
        .await?;
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM subagent_resume_requests")
            .fetch_one(&mut db)
            .await?,
        0
    );

    store
        .finish_child(&second, ChildTerminal::Failed, request.now)
        .await?;
    tokio::try_join!(
        store.reconcile_children(request.now, true, true, false),
        store.reconcile_children(request.now, true, true, false),
    )?;
    assert!(
        !store
            .claim_foreground_research_merge(&request.parent, request.now)
            .await?
    );
    let queued: Vec<(String, String, i64)> =
        sqlx::query_as("SELECT resume_id, state, attempts FROM subagent_resume_requests")
            .fetch_all(&mut db)
            .await?;
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].1, "PENDING");
    assert_eq!(queued[0].2, 0);
    store
        .reconcile_children(request.now, true, true, true)
        .await?;
    let replay: Vec<String> = sqlx::query_scalar("SELECT resume_id FROM subagent_resume_requests")
        .fetch_all(&mut db)
        .await?;
    assert_eq!(replay, [queued[0].0.clone()]);
    store
        .close_research_root(
            &request.parent.task_id,
            "subagent.parent_canceled",
            request.now,
        )
        .await?;
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT state FROM subagent_resume_requests")
            .fetch_one(&mut db)
            .await?,
        "CANCELED"
    );
    Ok(())
}

#[tokio::test]
async fn restart_recovers_only_an_undelivered_foreground_merge() -> Result<()> {
    use zen_agent_domain::{
        AssistantTurnCompletedPayload, RuntimeEventId, RuntimeEventKind, RuntimeEventRecord,
    };
    use zen_agent_ports::RuntimeEventStorePort;

    for delivered in [false, true] {
        let (_directory, store, mut db, request, children) = root_with_children(2).await?;
        for child in children {
            store
                .finish_child(&child, ChildTerminal::Failed, request.now)
                .await?;
        }
        assert!(
            store
                .claim_foreground_research_merge(&request.parent, request.now)
                .await?
        );
        if delivered {
            // Simulate a crash after the transcript event and before the task transition.
            store
                .append_event(RuntimeEventRecord {
                    event_id: RuntimeEventId(Uuid::new_v4()),
                    session_id: request.parent.session_id.clone(),
                    sequence_no: 0,
                    event_kind: RuntimeEventKind::AssistantTurnCompleted,
                    payload_json: serde_json::to_string(&AssistantTurnCompletedPayload {
                        task_id: request.parent.task_id.0.to_string(),
                        turn_id: request.parent.turn_id.to_string(),
                        assistant_text: "Already delivered".into(),
                    })?,
                    recorded_at: request.now,
                })
                .await?;
        }
        store
            .reconcile_children(request.now, true, true, false)
            .await?;
        let claim = || ClaimResearchResume {
            worker: Uuid::new_v4(),
            now: request.now,
            lease_secs: 30,
        };
        assert!(store.claim_research_resume(claim()).await?.is_none());
        store
            .reconcile_children(request.now, true, true, true)
            .await?;
        let claimed = store.claim_research_resume(claim()).await?;
        let (state, reason): (String, Option<String>) =
            sqlx::query_as("SELECT state,close_reason FROM delegation_roots")
                .fetch_one(&mut db)
                .await?;
        if delivered {
            assert!(claimed.is_none());
            assert_eq!(
                (state, reason),
                ("CLOSED".into(), Some("subagent.merge_completed".into()))
            );
        } else {
            assert_eq!(
                claimed
                    .expect("undelivered foreground merge must recover")
                    .root_task_id,
                request.parent.task_id
            );
            assert_eq!(state, "MERGING");
            assert!(store.claim_research_resume(claim()).await?.is_none());
        }
    }
    Ok(())
}

#[tokio::test]
async fn canceling_a_claimed_resume_fences_the_original_root() -> Result<()> {
    let (_directory, store, mut db, request, children) = root_with_children(2).await?;
    for child in children {
        store
            .finish_child(&child, ChildTerminal::Failed, request.now)
            .await?;
    }
    sqlx::query("UPDATE tasks SET lifecycle_state='COMPLETED' WHERE task_id=?")
        .bind(request.parent.task_id.0.to_string())
        .execute(&mut db)
        .await?;
    store
        .reconcile_children(request.now, true, true, false)
        .await?;
    let claim = || ClaimResearchResume {
        worker: Uuid::new_v4(),
        now: request.now,
        lease_secs: 30,
    };
    let lease = store.claim_research_resume(claim()).await?.unwrap();
    store
        .fence_parent_delegation(&lease.task_id, request.now)
        .await?;
    let states: (String, String, String) = sqlx::query_as(
        "SELECT r.state,q.state,t.lifecycle_state FROM delegation_roots r
         JOIN subagent_resume_requests q USING(root_task_id) JOIN tasks t ON t.task_id=q.resume_task_id",
    ).fetch_one(&mut db).await?;
    assert_eq!(
        states,
        ("CLOSED".into(), "CANCELED".into(), "CANCELED".into())
    );
    store
        .reconcile_children(request.now, true, true, true)
        .await?;
    assert!(store.claim_research_resume(claim()).await?.is_none());
    let children = store.list_subagents(&request.parent).await?;
    assert_eq!(
        children.children.len(),
        2,
        "historical parent can still inspect children"
    );
    Ok(())
}

#[tokio::test]
async fn recovery_reuses_the_same_task_until_dispatch_becomes_uncertain() -> Result<()> {
    let (_directory, store, mut db, request, mut children) = root_with_children(1).await?;
    let root = request.parent.task_id.0.to_string();
    sqlx::query("UPDATE tasks SET lifecycle_state='COMPLETED' WHERE task_id=?")
        .bind(&root)
        .execute(&mut db)
        .await?;
    store
        .reconcile_children(request.now, true, true, false)
        .await?;
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT state FROM delegation_roots")
            .fetch_one(&mut db)
            .await?,
        "SEALED"
    );
    let claim = |now| ClaimResearchResume {
        now,
        worker: Uuid::new_v4(),
        lease_secs: 30,
    };
    assert!(store
        .claim_research_resume(claim(request.now))
        .await?
        .is_none());
    store
        .finish_child(&children.pop().unwrap(), ChildTerminal::Failed, request.now)
        .await?;
    store
        .reconcile_children(request.now, true, true, false)
        .await?;

    let foreground = Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO tasks(task_id, session_id, turn_id, workspace_id, input_text, lifecycle_state, created_at, updated_at)
        SELECT ?, session_id, ?, workspace_id, 'new foreground turn', 'EXECUTING', created_at, updated_at
        FROM tasks WHERE task_id=?")
        .bind(&foreground).bind(Uuid::new_v4().to_string()).bind(&root).execute(&mut db).await?;
    assert!(store
        .claim_research_resume(claim(request.now))
        .await?
        .is_none());
    sqlx::query("UPDATE tasks SET lifecycle_state='COMPLETED' WHERE task_id=?")
        .bind(&foreground)
        .execute(&mut db)
        .await?;

    let (one, two) = tokio::try_join!(
        store.claim_research_resume(claim(request.now)),
        store.claim_research_resume(claim(request.now)),
    )?;
    assert_ne!(one.is_some(), two.is_some());
    let initial = one.or(two).unwrap();
    let later = request.now + Duration::seconds(31);
    store.reconcile_children(later, true, true, true).await?;
    let retry = store
        .claim_research_resume(claim(later))
        .await?
        .expect("an unsent expired resume can retry");
    assert_eq!(retry.resume_id, initial.resume_id);
    assert_eq!(retry.task_id, initial.task_id);
    assert_eq!(retry.turn_id, initial.turn_id);
    assert_eq!(retry.generation, initial.generation + 1);
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tasks WHERE resumed_from_task_id=?")
        .bind(&root)
        .fetch_one(&mut db)
        .await?;
    assert_eq!(count, 1);

    let mut key = ResearchRunKey {
        workspace_id: "workspace".into(),
        owner_id: retry.owner_id.to_string(),
        session_id: retry.session_id.0.to_string(),
        task_id: retry.task_id.0.to_string(),
        turn_id: retry.turn_id.to_string(),
        child_authority: None,
        resume_lease: None,
    };
    assert!(store.start_research_run(&key, later).await.is_err());
    key.resume_lease = Some(retry.clone());
    store.start_research_run(&key, later).await?;
    let mut stale = key.clone();
    stale.resume_lease = None;
    assert!(store
        .commit_parent_research_attempt(&stale, "missing-worker-authority", later, "fixture-policy", request.research.as_ref().unwrap(), ATTEMPT)
        .await
        .is_err());
    stale.resume_lease = Some(initial);
    assert!(store
        .commit_parent_research_attempt(&stale, "old-worker-authority", later, "fixture-policy", request.research.as_ref().unwrap(), ATTEMPT)
        .await
        .is_err());
    assert!(store.finish_research_run(&stale, later).await.is_err());
    assert!(store
        .commit_parent_research_attempt(&key, "potentially-sent", later, "fixture-policy", request.research.as_ref().unwrap(), ATTEMPT)
        .await?
        .is_some());
    let expired = later + Duration::seconds(31);
    assert!(store
        .commit_parent_research_attempt(&key, "after-lease", expired, "fixture-policy", request.research.as_ref().unwrap(), ATTEMPT)
        .await
        .is_err());
    store.reconcile_children(expired, true, true, true).await?;
    assert!(store.claim_research_resume(claim(expired)).await?.is_none());
    let state: (String, i64) =
        sqlx::query_as("SELECT state,attempts FROM subagent_resume_requests")
            .fetch_one(&mut db)
            .await?;
    assert_eq!(state, ("FAILED".into(), 2));
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT state FROM delegation_roots")
            .fetch_one(&mut db)
            .await?,
        "CLOSED"
    );
    Ok(())
}

#[tokio::test]
async fn recovery_abandons_the_same_resume_after_three_unsent_leases_expire() -> Result<()> {
    let (_directory, store, mut db, request, mut children) = root_with_children(1).await?;
    let root = request.parent.task_id.0.to_string();
    sqlx::query("UPDATE tasks SET lifecycle_state='COMPLETED' WHERE task_id=?")
        .bind(&root)
        .execute(&mut db)
        .await?;
    store
        .finish_child(&children.pop().unwrap(), ChildTerminal::Failed, request.now)
        .await?;
    store
        .reconcile_children(request.now, true, true, false)
        .await?;
    let mut now = request.now;
    let claim = |now| ClaimResearchResume {
        now,
        worker: Uuid::new_v4(),
        lease_secs: 30,
    };
    for generation in 1..=3 {
        let lease = store.claim_research_resume(claim(now)).await?.unwrap();
        assert_eq!(lease.generation, generation);
        now += Duration::seconds(31);
        store.reconcile_children(now, true, true, false).await?;
    }
    assert!(store.claim_research_resume(claim(now)).await?.is_none());
    let state: (String, String, i64) =
        sqlx::query_as("SELECT state,reason,attempts FROM subagent_resume_requests")
            .fetch_one(&mut db)
            .await?;
    assert_eq!(
        state,
        ("FAILED".into(), "subagent.resume_retry_exhausted".into(), 3)
    );
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tasks WHERE resumed_from_task_id=?")
        .bind(root)
        .fetch_one(&mut db)
        .await?;
    assert_eq!(count, 1);
    Ok(())
}

#[tokio::test]
async fn resume_delivery_commits_the_transcript_and_terminal_state_once() -> Result<()> {
    let (_directory, store, mut db, request, mut children) = root_with_children(1).await?;
    sqlx::query("UPDATE tasks SET lifecycle_state='COMPLETED' WHERE task_id=?")
        .bind(request.parent.task_id.0.to_string())
        .execute(&mut db)
        .await?;
    store
        .finish_child(&children.pop().unwrap(), ChildTerminal::Failed, request.now)
        .await?;
    store
        .reconcile_children(request.now, true, true, false)
        .await?;
    let lease = store
        .claim_research_resume(ClaimResearchResume {
            worker: Uuid::new_v4(),
            now: request.now,
            lease_secs: 30,
        })
        .await?
        .expect("resume is ready");
    let key = ResearchRunKey {
        workspace_id: "workspace".into(),
        owner_id: lease.owner_id.to_string(),
        session_id: lease.session_id.0.to_string(),
        task_id: lease.task_id.0.to_string(),
        turn_id: lease.turn_id.to_string(),
        child_authority: None,
        resume_lease: Some(lease.clone()),
    };
    let report = "## Evidence gaps\n\n- No child evidence was available.";
    assert!(store
        .publish_research_resume(&key, report, request.now)
        .await
        .is_err());
    store.start_research_run(&key, request.now).await?;
    assert!(store
        .commit_parent_research_attempt(&key, "merge-attempt", request.now, "fixture-policy", request.research.as_ref().unwrap(), ATTEMPT)
        .await?
        .is_some());
    assert!(store
        .publish_research_resume(&key, report, request.now)
        .await
        .is_err());
    store.finish_research_run(&key, request.now).await?;
    let mut stale = key.clone();
    stale.resume_lease.as_mut().unwrap().generation += 1;
    assert!(store
        .publish_research_resume(&stale, report, request.now)
        .await
        .is_err());
    assert!(store
        .publish_research_resume(&key, report, request.now + Duration::seconds(31))
        .await
        .is_err());

    sqlx::query(
        "CREATE TRIGGER fail_resume_close BEFORE UPDATE ON delegation_roots
        WHEN NEW.state='CLOSED' BEGIN SELECT RAISE(ABORT,'fixture commit interrupted'); END",
    )
    .execute(&mut db)
    .await?;
    assert!(store
        .publish_research_resume(&key, report, request.now)
        .await
        .is_err());
    let state = || {
        "SELECT r.state, q.state, t.lifecycle_state, (SELECT COUNT(*) FROM runtime_events
        WHERE event_kind='AssistantTurnCompleted') FROM subagent_resume_requests q
        JOIN delegation_roots r USING(root_task_id) JOIN tasks t ON t.task_id=q.resume_task_id"
    };
    let before: (String, String, String, i64) = sqlx::query_as(state()).fetch_one(&mut db).await?;
    assert_eq!(
        before,
        ("MERGING".into(), "STARTED".into(), "EXECUTING".into(), 0)
    );
    sqlx::query("DROP TRIGGER fail_resume_close")
        .execute(&mut db)
        .await?;

    let (first, second) = tokio::try_join!(
        store.publish_research_resume(&key, report, request.now),
        store.publish_research_resume(&key, report, request.now),
    )?;
    assert_eq!(first, second);
    assert!(store
        .publish_research_resume(&key, "different report", request.now)
        .await
        .is_err());
    assert!(store
        .publish_research_resume(&stale, report, request.now)
        .await
        .is_err());
    store
        .reconcile_children(request.now + Duration::seconds(31), true, true, true)
        .await?;
    let after: (String, String, String, i64) = sqlx::query_as(state()).fetch_one(&mut db).await?;
    assert_eq!(
        after,
        ("CLOSED".into(), "COMPLETED".into(), "COMPLETED".into(), 1)
    );
    let delivered: (String, i64, String) = sqlx::query_as(
        "SELECT session_id, sequence_no,
        json_extract(payload_json, '$.assistant_text') FROM runtime_events
        WHERE event_kind='AssistantTurnCompleted' AND json_extract(payload_json, '$.turn_id')=?",
    )
    .bind(&key.turn_id)
    .fetch_one(&mut db)
    .await?;
    assert_eq!(delivered, (key.session_id, first, report.into()));
    Ok(())
}
