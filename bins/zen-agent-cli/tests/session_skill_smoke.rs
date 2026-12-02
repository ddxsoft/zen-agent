mod support;

#[tokio::test]
async fn non_interactive_session_skill_commands_use_service_revision() -> anyhow::Result<()> {
    let (endpoint, shutdown_tx, server_task) = support::spawn_daily_skill_test_server().await?;
    let session_id = support::start_session(endpoint.clone()).await?;

    let initial = zen_agent_cli::run_session_skill_status_command(
        endpoint.clone(),
        session_id.clone(),
        false,
    )
    .await?;
    assert!(initial.contains("revision: 0"));
    assert!(initial.contains("active_session_skill: none"));

    let skill_name = "skill.safe-execution";
    let review = zen_agent_cli::run_session_skill_attach_command(
        endpoint.clone(),
        session_id.clone(),
        skill_name.to_owned(),
        true,
    )
    .await?;
    let review: serde_json::Value = serde_json::from_str(&review)?;
    let client = zen_agent_client::SkillClient::connect(&endpoint).await?;
    assert!(client
        .get_session_skill_state(session_id.clone())
        .await?
        .active
        .is_empty());
    let attached = client
        .confirm_skill_use(zen_agent_client::ConfirmSkillUseRequest {
            session_id: session_id.clone(),
            skill_name: skill_name.to_owned(),
            proposal_id: review["proposal_id"].as_str().expect("proposal").to_owned(),
            expected_revision: review["expected_revision"].as_u64().expect("revision"),
            operator_source: "operator_cli".into(),
        })
        .await?;
    assert_eq!(attached.state.revision, 1);
    assert_eq!(
        attached.outcome,
        zen_agent_client::SkillUseOutcome::Attached
    );

    let detached = zen_agent_cli::run_session_skill_detach_command(
        endpoint,
        session_id,
        "skill.safe-execution".to_owned(),
        false,
    )
    .await?;
    assert!(detached.contains("revision: 2"));
    assert!(detached.contains("active_session_skill: none"));

    support::shutdown_test_server(shutdown_tx, server_task).await?;
    Ok(())
}
