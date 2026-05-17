use time::{Duration, OffsetDateTime};
use zen_agent_app::{
    build_autonomy_audit_write_failing_test_service, build_sqlite_backed_app_service,
    AutonomyDecisionRequest, CreateScheduleIntentRequest, DraftFollowUpResumeRequest,
    GrantDelegationScopeRequest,
};

#[tokio::test]
async fn autonomy_policy_requires_scope_and_records_audit_for_actions() -> anyhow::Result<()> {
    let service = build_sqlite_backed_app_service().await?;
    let session = service.start_session().await?;
    let goal = service
        .create_stewardship_goal(zen_agent_app::CreateStewardshipGoalRequest {
            title: "Prepare reply".to_owned(),
            success_criteria: "Draft only before send.".to_owned(),
            stewardship_scope: "Draft only.".to_owned(),
        })
        .await?;

    let blocked = service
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
        .set_workspace_autonomy_level("default", "SCOPED_AUTO_ACTION")
        .await?;
    let scope = service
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

    let audit = service.list_autonomy_audit_events("default", 20).await?;
    assert!(audit
        .iter()
        .any(|event| event.event_kind == "DECISION_RECORDED"));
    Ok(())
}

#[tokio::test]
async fn schedule_intent_required_autonomy_above_workspace_level_needs_review() -> anyhow::Result<()>
{
    let service = build_sqlite_backed_app_service().await?;
    service
        .set_workspace_autonomy_level("default", "OBSERVE_ONLY")
        .await?;
    let goal = service
        .create_stewardship_goal(zen_agent_app::CreateStewardshipGoalRequest {
            title: "Autonomy schedule".to_owned(),
            success_criteria: "schedule needs review".to_owned(),
            stewardship_scope: "schedule".to_owned(),
        })
        .await?;
    let intent = service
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
    assert_eq!(intent.watch_trigger_created, false);
    Ok(())
}

#[tokio::test]
async fn autonomy_audit_snapshots_preserve_workspace_evidence() -> anyhow::Result<()> {
    let service = build_sqlite_backed_app_service().await?;
    let goal = service
        .create_stewardship_goal(zen_agent_app::CreateStewardshipGoalRequest {
            title: "Audit ownership".to_owned(),
            success_criteria: "audit workspace is explicit".to_owned(),
            stewardship_scope: "autonomy".to_owned(),
        })
        .await?;

    service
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
        .list_autonomy_audit_events("workspace-a", 20)
        .await?;
    assert!(audit.iter().any(|event| {
        event.workspace_id == "workspace-a"
            && event.evidence.contains("workspace=workspace-a")
            && event.evidence.contains("channel=email.default")
    }));
    assert!(service
        .list_autonomy_audit_events("default", 20)
        .await?
        .is_empty());
    Ok(())
}

#[tokio::test]
async fn autonomy_audit_write_failure_blocks_decision() -> anyhow::Result<()> {
    let service = build_autonomy_audit_write_failing_test_service().await?;
    let decision = service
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
    let service = build_sqlite_backed_app_service().await?;
    service
        .set_workspace_autonomy_level("default", "SCOPED_AUTO_ACTION")
        .await?;
    let session = service.start_session().await?;
    let goal = service
        .create_stewardship_goal(zen_agent_app::CreateStewardshipGoalRequest {
            title: "Scoped draft".to_owned(),
            success_criteria: "delegation required".to_owned(),
            stewardship_scope: "draft".to_owned(),
        })
        .await?;
    let follow_up = service
        .create_follow_up(zen_agent_app::CreateFollowUpRequest {
            goal_id: goal.goal_id.clone(),
            session_id: session.session_id,
            action_summary: "draft only when delegated".to_owned(),
        })
        .await?;
    service
        .manual_resume_follow_up(&follow_up.follow_up_task_id, "ready".to_owned())
        .await?;

    let blocked = service
        .draft_resume_follow_up(DraftFollowUpResumeRequest {
            follow_up_task_id: follow_up.follow_up_task_id.clone(),
            operator_reason: "needs delegation".to_owned(),
        })
        .await?;
    assert_eq!(blocked.status, "BLOCKED");

    service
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
        .draft_resume_follow_up(DraftFollowUpResumeRequest {
            follow_up_task_id: follow_up.follow_up_task_id,
            operator_reason: "delegated".to_owned(),
        })
        .await?;
    assert_eq!(allowed.status, "DRAFT_CREATED");
    assert_eq!(allowed.autonomy_decision_kind, "ALLOWED");
    Ok(())
}
