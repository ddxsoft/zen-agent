use time::{Duration, OffsetDateTime};
use zen_agent_app::{
    AutonomyDecisionRequest, CreateFollowUpRequest, CreateStewardshipGoalRequest,
    GrantDelegationScopeRequest,
};

#[tokio::test]
async fn revoked_delegation_blocks_new_autonomous_follow_up_action() -> anyhow::Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let session = service.session().start_session().await?;
    let goal = service
        .stewardship()
        .create_stewardship_goal(CreateStewardshipGoalRequest {
            title: "Track reply".to_owned(),
            success_criteria: "Prepare a draft.".to_owned(),
            stewardship_scope: "Draft only.".to_owned(),
        })
        .await?;
    let follow_up = service
        .stewardship()
        .create_follow_up(CreateFollowUpRequest {
            goal_id: goal.goal_id.clone(),
            session_id: session.session_id.clone(),
            action_summary: "Prepare draft".to_owned(),
        })
        .await?;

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
            allowed_actions: vec!["FOLLOW_UP_RESUME".to_owned()],
            allowed_tools: vec![],
            allowed_channels: vec![],
            starts_at: OffsetDateTime::now_utc(),
            expires_at: OffsetDateTime::now_utc() + Duration::hours(1),
            grant_reason: "operator allowed follow-up resume".to_owned(),
        })
        .await?;

    service
        .autonomy()
        .revoke_delegation_scope(&scope.delegation_scope_id, "operator revoked".to_owned())
        .await?;
    let decision = service
        .autonomy()
        .decide_autonomy(AutonomyDecisionRequest {
            workspace_id: "default".to_owned(),
            goal_id: Some(goal.goal_id.clone()),
            session_id: Some(session.session_id.clone()),
            action_kind: "FOLLOW_UP_RESUME".to_owned(),
            channel_adapter_id: None,
            tool_name: None,
            reason: format!("resume follow-up {}", follow_up.follow_up_task_id),
        })
        .await?;

    assert_eq!(decision.decision_kind, "BLOCKED");
    assert!(decision.reason.contains("revoked") || decision.reason.contains("delegation"));
    Ok(())
}
