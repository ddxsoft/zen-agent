use zen_agent_app::AutonomyDecisionRequest;

#[tokio::test]
async fn channel_send_requires_approval_without_matching_delegation() -> anyhow::Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    service
        .autonomy()
        .set_workspace_autonomy_level("default", "ASK_BEFORE_ACTION")
        .await?;

    let decision = service
        .autonomy()
        .decide_autonomy(AutonomyDecisionRequest {
            workspace_id: "default".to_owned(),
            goal_id: None,
            session_id: None,
            action_kind: "CHANNEL_SEND".to_owned(),
            channel_adapter_id: Some("feishu".to_owned()),
            tool_name: None,
            reason: "send assistant response to team channel".to_owned(),
        })
        .await?;

    assert_eq!(decision.decision_kind, "REQUIRES_APPROVAL");
    assert!(decision.reason.contains("approval"));
    Ok(())
}

#[tokio::test]
async fn autonomous_tool_execution_preserves_policy_required_approval() -> anyhow::Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let goal = service
        .stewardship()
        .create_stewardship_goal(zen_agent_app::CreateStewardshipGoalRequest {
            title: "Prepare file update".to_owned(),
            success_criteria: "Do not write without approval.".to_owned(),
            stewardship_scope: "Safe local preparation.".to_owned(),
        })
        .await?;
    service
        .autonomy()
        .set_workspace_autonomy_level("default", "SCOPED_AUTO_ACTION")
        .await?;
    service
        .autonomy()
        .grant_delegation_scope(zen_agent_app::GrantDelegationScopeRequest {
            workspace_id: "default".to_owned(),
            goal_id: goal.goal_id.clone(),
            autonomy_level: "SCOPED_AUTO_ACTION".to_owned(),
            allowed_actions: vec!["TOOL_EXECUTION".to_owned()],
            allowed_tools: vec!["native.fs.write".to_owned()],
            allowed_channels: vec![],
            starts_at: time::OffsetDateTime::now_utc(),
            expires_at: time::OffsetDateTime::now_utc() + time::Duration::hours(1),
            grant_reason: "operator allowed scoped tool consideration".to_owned(),
        })
        .await?;

    let decision = service
        .autonomy()
        .decide_autonomy(AutonomyDecisionRequest {
            workspace_id: "default".to_owned(),
            goal_id: Some(goal.goal_id),
            session_id: None,
            action_kind: "TOOL_EXECUTION".to_owned(),
            channel_adapter_id: None,
            tool_name: Some("native.fs.write".to_owned()),
            reason: "autonomous file write".to_owned(),
        })
        .await?;

    assert_eq!(decision.decision_kind, "REQUIRES_APPROVAL");
    assert!(decision.reason.contains("policy") || decision.reason.contains("approval"));
    Ok(())
}

#[test]
fn channel_delivery_source_authorization_is_explicit_and_revalidated() {
    let contracts = include_str!("../src/app/contracts.rs");
    let composition = include_str!("../src/app/composition.rs");
    let governance = include_str!("../src/channel/workflow/governance.rs");
    let delivery = include_str!("../src/channel/workflow/delivery.rs");

    for required in [
        "struct ChannelDeliverySourceAuthorization",
        "trait ChannelDeliverySourceAuthorizationPort",
        "inspect_channel_delivery_source",
    ] {
        assert!(
            contracts.contains(required),
            "missing source contract: {required}"
        );
    }
    assert!(composition.contains("RuntimeChannelDeliverySourceAuthorization"));
    assert!(governance.contains("ChannelDeliveryPurpose::Scheduled"));
    assert!(governance.contains("ChannelDeliveryPurpose::Delegated"));
    assert!(governance.contains("inspect_channel_delivery_source"));
    assert!(delivery.contains("queue_scheduled_channel_response"));
    assert!(delivery.contains("ChannelDeliverySourceEvidence"));
}
