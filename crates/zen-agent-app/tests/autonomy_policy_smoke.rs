use time::{Duration, OffsetDateTime};
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_app::{
    ActivateScheduleIntentRequest, AutonomyDecisionRequest, CreateScheduleIntentRequest,
    DraftFollowUpResumeRequest, ExecuteScheduledAutomationRunsRequest, GrantDelegationScopeRequest,
};
use zen_agent_domain::{AutonomyActionKind, AutonomyLevel, DelegationScope, DelegationScopeId};
use zen_agent_ports::{AutonomyStorePort, StewardshipStorePort};

#[tokio::test]
async fn autonomy_policy_requires_scope_and_records_audit_for_actions() -> anyhow::Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let session = service.session().start_session().await?;
    let goal = service
        .stewardship()
        .create_stewardship_goal(zen_agent_app::CreateStewardshipGoalRequest {
            title: "Prepare reply".to_owned(),
            success_criteria: "Draft only before send.".to_owned(),
            stewardship_scope: "Draft only.".to_owned(),
        })
        .await?;

    let blocked = service
        .autonomy()
        .decide_autonomy(AutonomyDecisionRequest {
            workspace_id: "default".to_owned(),
            goal_id: Some(goal.goal_id.clone()),
            session_id: Some(session.session_id.clone()),
            action_kind: "CHANNEL_SEND".to_owned(),
            channel_adapter_id: Some("email".to_owned()),
            tool_name: None,
            reason: "send draft externally".to_owned(),
        })
        .await?;
    assert_eq!(blocked.decision_kind, "BLOCKED");

    service
        .autonomy()
        .set_workspace_autonomy_level("default", "SCOPED_AUTO_ACTION")
        .await?;
    let scope = service
        .autonomy()
        .grant_delegation_scope(GrantDelegationScopeRequest {
            workspace_id: "default".to_owned(),
            goal_id: goal.goal_id.clone(),
            autonomy_level: "SCOPED_AUTO_ACTION".to_owned(),
            allowed_actions: vec!["DRAFT_RESPONSE".to_owned()],
            allowed_tools: vec!["stub.safe_tool".to_owned()],
            allowed_channels: vec!["email".to_owned()],
            starts_at: OffsetDateTime::now_utc(),
            expires_at: OffsetDateTime::now_utc() + Duration::hours(1),
            grant_reason: "operator allowed draft preparation".to_owned(),
        })
        .await?;
    assert_eq!(scope.state, "ACTIVE");

    let allowed = service
        .autonomy()
        .decide_autonomy(AutonomyDecisionRequest {
            workspace_id: "default".to_owned(),
            goal_id: Some(goal.goal_id.clone()),
            session_id: Some(session.session_id.clone()),
            action_kind: "DRAFT_RESPONSE".to_owned(),
            channel_adapter_id: Some("email".to_owned()),
            tool_name: Some("stub.safe_tool".to_owned()),
            reason: "prepare draft".to_owned(),
        })
        .await?;
    assert_eq!(allowed.decision_kind, "ALLOWED");

    let audit = service
        .autonomy()
        .list_autonomy_audit_events("default", 20)
        .await?;
    assert!(audit
        .iter()
        .any(|event| event.event_kind == "DECISION_RECORDED"));
    Ok(())
}

#[tokio::test]
async fn schedule_intent_required_autonomy_above_workspace_level_needs_review() -> anyhow::Result<()>
{
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    service
        .autonomy()
        .set_workspace_autonomy_level("default", "OBSERVE_ONLY")
        .await?;
    let goal = service
        .stewardship()
        .create_stewardship_goal(zen_agent_app::CreateStewardshipGoalRequest {
            title: "Autonomy schedule".to_owned(),
            success_criteria: "schedule needs review".to_owned(),
            stewardship_scope: "schedule".to_owned(),
        })
        .await?;
    let intent = service
        .stewardship()
        .create_schedule_intent(CreateScheduleIntentRequest {
            workspace_id: "default".to_owned(),
            goal_id: Some(goal.goal_id),
            natural_language: "daily at 09:00 UTC draft a report".to_owned(),
            target_channel_id: None,
            allowed_tools: vec![],
            required_autonomy_level: "DRAFT_ONLY".to_owned(),
        })
        .await?;

    assert_eq!(intent.state, "REVIEW_NEEDED");
    assert!(intent.review_note.contains("autonomy"));
    assert!(!intent.watch_trigger_created);
    Ok(())
}

#[tokio::test]
async fn autonomy_audit_snapshots_preserve_workspace_evidence() -> anyhow::Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let goal = service
        .stewardship()
        .create_stewardship_goal(zen_agent_app::CreateStewardshipGoalRequest {
            title: "Audit ownership".to_owned(),
            success_criteria: "audit workspace is explicit".to_owned(),
            stewardship_scope: "autonomy".to_owned(),
        })
        .await?;

    service
        .autonomy()
        .decide_autonomy(AutonomyDecisionRequest {
            workspace_id: "workspace-a".to_owned(),
            goal_id: Some(goal.goal_id),
            session_id: None,
            action_kind: "CHANNEL_SEND".to_owned(),
            channel_adapter_id: Some("email.default".to_owned()),
            tool_name: None,
            reason: "verify explicit workspace".to_owned(),
        })
        .await?;

    let audit = service
        .autonomy()
        .list_autonomy_audit_events("workspace-a", 20)
        .await?;
    assert!(audit.iter().any(|event| {
        event.workspace_id == "workspace-a"
            && event.evidence.contains("workspace=workspace-a")
            && event.evidence.contains("channel=email.default")
    }));
    assert!(service
        .autonomy()
        .list_autonomy_audit_events("default", 20)
        .await?
        .is_empty());
    Ok(())
}

#[tokio::test]
async fn autonomy_audit_write_failure_blocks_decision() -> anyhow::Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_autonomy_audit_write_failing()
        .await?;
    let decision = service
        .autonomy()
        .decide_autonomy(AutonomyDecisionRequest {
            workspace_id: "workspace-a".to_owned(),
            goal_id: None,
            session_id: None,
            action_kind: "CHANNEL_SEND".to_owned(),
            channel_adapter_id: Some("email.default".to_owned()),
            tool_name: None,
            reason: "audit failure must block".to_owned(),
        })
        .await?;
    assert_eq!(decision.decision_kind, "BLOCKED");
    assert!(decision.reason.contains("autonomy audit write failed"));
    Ok(())
}

#[tokio::test]
async fn scoped_auto_action_requires_draft_response_delegation() -> anyhow::Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    service
        .autonomy()
        .set_workspace_autonomy_level("default", "SCOPED_AUTO_ACTION")
        .await?;
    let session = service.session().start_session().await?;
    let goal = service
        .stewardship()
        .create_stewardship_goal(zen_agent_app::CreateStewardshipGoalRequest {
            title: "Scoped draft".to_owned(),
            success_criteria: "delegation required".to_owned(),
            stewardship_scope: "draft".to_owned(),
        })
        .await?;
    let follow_up = service
        .stewardship()
        .create_follow_up(zen_agent_app::CreateFollowUpRequest {
            goal_id: goal.goal_id.clone(),
            session_id: session.session_id,
            action_summary: "draft only when delegated".to_owned(),
        })
        .await?;
    service
        .stewardship()
        .manual_resume_follow_up(&follow_up.follow_up_task_id, "ready".to_owned())
        .await?;

    let blocked = service
        .stewardship()
        .draft_resume_follow_up(DraftFollowUpResumeRequest {
            follow_up_task_id: follow_up.follow_up_task_id.clone(),
            operator_reason: "needs delegation".to_owned(),
        })
        .await?;
    assert_eq!(blocked.status, "BLOCKED");

    service
        .autonomy()
        .grant_delegation_scope(GrantDelegationScopeRequest {
            workspace_id: "default".to_owned(),
            goal_id: goal.goal_id,
            autonomy_level: "SCOPED_AUTO_ACTION".to_owned(),
            allowed_actions: vec!["DRAFT_RESPONSE".to_owned()],
            allowed_tools: vec![],
            allowed_channels: vec![],
            starts_at: OffsetDateTime::now_utc(),
            expires_at: OffsetDateTime::now_utc() + Duration::hours(1),
            grant_reason: "allow draft response".to_owned(),
        })
        .await?;

    let allowed = service
        .stewardship()
        .draft_resume_follow_up(DraftFollowUpResumeRequest {
            follow_up_task_id: follow_up.follow_up_task_id,
            operator_reason: "delegated".to_owned(),
        })
        .await?;
    assert_eq!(allowed.status, "DRAFT_CREATED");
    assert_eq!(allowed.autonomy_decision_kind, "ALLOWED");
    Ok(())
}

#[tokio::test]
async fn ask_before_action_scheduled_automation_creates_approval_request() -> anyhow::Result<()> {
    scheduled_confirmation_lifecycle("approve").await
}

#[tokio::test]
async fn scheduled_approval_denial_never_dispatches() -> anyhow::Result<()> {
    scheduled_confirmation_lifecycle("deny").await
}

#[tokio::test]
async fn scheduled_approval_expiry_never_dispatches() -> anyhow::Result<()> {
    scheduled_confirmation_lifecycle("expire").await
}

async fn scheduled_confirmation_lifecycle(decision: &str) -> anyhow::Result<()> {
    let db_url = temp_sqlite_database_url("m6-ask-before-scheduled");
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        .build_app()
        .await?;
    service
        .autonomy()
        .set_workspace_autonomy_level("default", "ASK_BEFORE_ACTION")
        .await?;
    let goal = service
        .stewardship()
        .create_stewardship_goal(zen_agent_app::CreateStewardshipGoalRequest {
            title: "Scheduled approval".to_owned(),
            success_criteria: "operator approval is required".to_owned(),
            stewardship_scope: "ask before action".to_owned(),
        })
        .await?;
    let intent = service
        .stewardship()
        .create_schedule_intent(CreateScheduleIntentRequest {
            workspace_id: "default".to_owned(),
            goal_id: Some(goal.goal_id.clone()),
            natural_language: "daily at 09:00 UTC scheduled approval report".to_owned(),
            target_channel_id: None,
            allowed_tools: vec![],
            required_autonomy_level: "ASK_BEFORE_ACTION".to_owned(),
        })
        .await?;
    service
        .stewardship()
        .approve_schedule_intent(&intent.schedule_intent_id, "operator approved".to_owned())
        .await?
        .expect("approved");
    let activated = service
        .stewardship()
        .activate_schedule_intent(zen_agent_app::ActivateScheduleIntentRequest {
            schedule_intent_id: intent.schedule_intent_id,
            operator_note: "activate recurring trigger".to_owned(),
        })
        .await?;
    let due = force_recurring_trigger_due(&db_url, &activated.watch_trigger_id).await?;
    service
        .stewardship()
        .evaluate_follow_up_triggers(due + Duration::minutes(1), 10)
        .await?;

    let tick = service
        .stewardship()
        .execute_scheduled_automation_runs(ExecuteScheduledAutomationRunsRequest {
            workspace_id: "default".to_owned(),
            now: due + Duration::minutes(2),
            limit: 10,
        })
        .await?;

    assert_eq!(tick.approval_created_count, 1);
    assert_eq!(tick.delivery_queued_count, 0);
    assert_eq!(tick.tool_executed_count, 0);
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let runs = store
        .list_scheduled_automation_runs_for_goal(
            &zen_agent_domain::StewardshipGoalId(uuid::Uuid::parse_str(&goal.goal_id)?),
            10,
        )
        .await?;
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].state.as_str(), "APPROVAL_PENDING");
    let approval_id = runs[0]
        .approval_request_id
        .clone()
        .expect("approval request id");
    let execution = store
        .get_scheduled_automation_execution(&runs[0].scheduled_automation_run_id)
        .await?
        .expect("execution");
    assert_eq!(
        approval_id,
        zen_agent_domain::scheduled_action_uuid(&execution.action_identity, "approval-request")
            .to_string()
    );
    let approval = service
        .task()
        .get_approval_request(approval_id.clone())
        .await?
        .expect("approval");
    assert_eq!(approval.approval_state, "PENDING");
    assert!(
        approval.sandbox_approval.is_some(),
        "scheduled approvals must use scoped Once authority"
    );
    assert!(approval.safety_context.is_none());

    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    let approval_session_id: String =
        sqlx::query_scalar("SELECT session_id FROM tasks WHERE task_id=?")
            .bind(&approval.task_id)
            .fetch_one(&pool)
            .await?;
    let legacy_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM approval_requests")
        .fetch_one(&pool)
        .await?;
    assert_eq!(
        legacy_count, 0,
        "schedule must not write Legacy authorization"
    );
    if decision == "expire" {
        let result = service
            .task()
            .expire_pending_approvals(zen_agent_app::ExpirePendingApprovalsInput {
                now: OffsetDateTime::now_utc() + Duration::hours(1),
                limit: 100,
            })
            .await?;
        assert_eq!(result.expired_count, 1);
        assert!(service
            .task()
            .respond_approval(approval_id.clone(), "approve".into(), "late".into())
            .await
            .is_err());
    } else {
        let result = service
            .task()
            .respond_approval(approval_id.clone(), decision.into(), "review".into())
            .await?;
        assert_ne!(result.task_lifecycle_state, "WAITING_APPROVAL");
        let before = service
            .session()
            .list_runtime_events_after(approval_session_id.clone(), 0)
            .await?
            .len();
        let _ = service
            .task()
            .respond_approval(approval_id.clone(), decision.into(), "repeat".into())
            .await;
        let after = service
            .session()
            .list_runtime_events_after(approval_session_id.clone(), 0)
            .await?
            .len();
        assert_eq!(
            before, after,
            "repeated callback must not repeat completion"
        );
    }
    let state = service
        .task()
        .get_approval_request(approval_id)
        .await?
        .expect("request");
    assert_eq!(
        state.approval_state,
        match decision {
            "approve" => "CONSUMED",
            "deny" => "DENIED",
            _ => "EXPIRED",
        }
    );
    let calls: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tool_calls WHERE task_id=?")
        .bind(&approval.task_id)
        .fetch_one(&pool)
        .await?;
    assert_eq!(calls, 0);

    Ok(())
}

#[tokio::test]
async fn audit_write_failure_blocks_scheduled_autonomous_action() -> anyhow::Result<()> {
    let db_url = temp_sqlite_database_url("m6-scheduled-audit-fail");
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        .build_autonomy_audit_write_failing()
        .await?;
    let setup_store = SqliteRuntimeStateStore::connect(&db_url).await?;
    setup_store
        .set_workspace_autonomy_level("default", AutonomyLevel::ScopedAutoAction)
        .await?;
    let goal = service
        .stewardship()
        .create_stewardship_goal(zen_agent_app::CreateStewardshipGoalRequest {
            title: "Audit failure scheduled tool".to_owned(),
            success_criteria: "audit failure blocks autonomous action".to_owned(),
            stewardship_scope: "scheduled tool".to_owned(),
        })
        .await?;
    let intent = service
        .stewardship()
        .create_schedule_intent(CreateScheduleIntentRequest {
            workspace_id: "default".to_owned(),
            goal_id: Some(goal.goal_id.clone()),
            natural_language: "daily at 09:00 UTC scheduled audit failure".to_owned(),
            target_channel_id: None,
            allowed_tools: vec!["native.echo".to_owned()],
            required_autonomy_level: "SCOPED_AUTO_ACTION".to_owned(),
        })
        .await?;
    service
        .stewardship()
        .approve_schedule_intent(&intent.schedule_intent_id, "operator approved".to_owned())
        .await?
        .expect("approved");
    let activated = service
        .stewardship()
        .activate_schedule_intent(ActivateScheduleIntentRequest {
            schedule_intent_id: intent.schedule_intent_id,
            operator_note: "activate recurring trigger".to_owned(),
        })
        .await?;
    let starts_at = OffsetDateTime::now_utc() - Duration::minutes(1);
    setup_store
        .upsert_delegation_scope(DelegationScope::new(
            DelegationScopeId(uuid::Uuid::new_v4()),
            "default",
            zen_agent_domain::StewardshipGoalId(uuid::Uuid::parse_str(&goal.goal_id)?),
            AutonomyLevel::ScopedAutoAction,
            vec![AutonomyActionKind::ToolExecution],
            vec!["native.echo".to_owned()],
            vec![],
            starts_at,
            starts_at + Duration::hours(1),
            "allow scheduled tool",
        ))
        .await?;
    let due = force_recurring_trigger_due(&db_url, &activated.watch_trigger_id).await?;
    service
        .stewardship()
        .evaluate_follow_up_triggers(due + Duration::minutes(1), 10)
        .await?;

    let tick = service
        .stewardship()
        .execute_scheduled_automation_runs(ExecuteScheduledAutomationRunsRequest {
            workspace_id: "default".to_owned(),
            now: due + Duration::minutes(2),
            limit: 10,
        })
        .await?;

    assert_eq!(tick.blocked_count, 1);
    assert_eq!(tick.tool_executed_count, 0);
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let runs = store
        .list_scheduled_automation_runs_for_goal(
            &zen_agent_domain::StewardshipGoalId(uuid::Uuid::parse_str(&goal.goal_id)?),
            10,
        )
        .await?;
    assert!(runs[0]
        .blocked_reason
        .contains("autonomy audit write failed"));
    assert!(runs[0].tool_call_id.is_none());
    Ok(())
}

async fn force_recurring_trigger_due(
    db_url: &str,
    trigger_id: &str,
) -> anyhow::Result<OffsetDateTime> {
    let store = SqliteRuntimeStateStore::connect(db_url).await?;
    let mut trigger = store
        .get_watch_trigger(&zen_agent_domain::WatchTriggerId(uuid::Uuid::parse_str(
            trigger_id,
        )?))
        .await?
        .expect("trigger");
    let due = OffsetDateTime::now_utc() - Duration::minutes(5);
    trigger.due_at = Some(due);
    trigger.next_due_at = Some(due);
    store.upsert_watch_trigger(trigger).await?;
    Ok(due)
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", uuid::Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}
