use time::{Duration, OffsetDateTime};
use zen_agent_app::{
    AutonomyDecisionRequest, GrantDelegationScopeRequest, build_sqlite_backed_app_service,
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
    assert!(
        audit
            .iter()
            .any(|event| event.event_kind == "DECISION_RECORDED")
    );
    Ok(())
}
