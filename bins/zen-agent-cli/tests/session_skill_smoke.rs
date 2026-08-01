mod support;

#[tokio::test]
async fn non_interactive_session_skill_commands_use_service_revision() -> anyhow::Result<()> {
    let (endpoint, shutdown_tx, server_task) = support::spawn_test_server().await?;
    let session_id = support::start_session(endpoint.clone()).await?;

    let initial = zen_agent_cli::run_session_skill_status_command(
        endpoint.clone(),
        session_id.clone(),
        false,
    )
    .await?;
    assert!(initial.contains("revision: 0"));
    assert!(initial.contains("active_session_skill: none"));

    let attached = zen_agent_cli::run_session_skill_attach_command(
        endpoint.clone(),
        session_id.clone(),
        "skill.safe-execution".to_owned(),
        false,
    )
    .await?;
    assert!(attached.contains("revision: 1"));
    assert!(attached.contains("active_session_skill: skill.safe-execution"));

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
