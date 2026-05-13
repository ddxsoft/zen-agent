use anyhow::Result;

#[tokio::test]
async fn active_profile_facts_are_injected_into_system_context() -> Result<()> {
    let service = zen_agent_app::build_memory_aware_test_service().await?;
    let started = service.start_session().await?;

    service
        .submit_prompt(
            started.session_id.clone(),
            "concise implementation plan".to_owned(),
        )
        .await?;
    service
        .submit_prompt(
            started.session_id.clone(),
            "another concise implementation plan".to_owned(),
        )
        .await?;

    let captured = service
        .submit_prompt_and_capture_messages(
            started.session_id.clone(),
            "use my preferences".to_owned(),
        )
        .await?;

    assert!(captured[0].content.contains("ACTIVE PROFILE FACTS"));
    assert!(captured[0]
        .content
        .contains("Prefer concise implementation plans."));
    Ok(())
}

#[tokio::test]
async fn disabled_profile_facts_are_not_injected() -> Result<()> {
    let service = zen_agent_app::build_memory_aware_test_service().await?;
    let started = service.start_session().await?;
    service
        .submit_prompt(
            started.session_id.clone(),
            "concise implementation plan".to_owned(),
        )
        .await?;
    service
        .submit_prompt(
            started.session_id.clone(),
            "another concise implementation plan".to_owned(),
        )
        .await?;

    let fact = service
        .list_profile_facts(Some("ACTIVE".to_owned()), 16)
        .await?
        .into_iter()
        .find(|fact| fact.profile_key == "preference.output.concise_plans")
        .expect("active fact");
    service
        .disable_profile_fact(fact.profile_fact_id, "operator disabled".to_owned())
        .await?;

    let captured = service
        .submit_prompt_and_capture_messages(started.session_id, "use my preferences".to_owned())
        .await?;
    assert!(!captured[0].content.contains("ACTIVE PROFILE FACTS"));
    Ok(())
}
