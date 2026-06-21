use anyhow::Result;

#[tokio::test]
async fn first_matching_experience_creates_candidate_profile_fact() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "please produce a concise implementation plan".to_owned(),
        )
        .await?;

    let facts = service.learning().list_profile_facts(None, 16).await?;
    assert!(facts.iter().any(|fact| {
        fact.profile_key == "preference.output.concise_plans"
            && fact.state == "CANDIDATE"
            && fact.stable_evidence_count == 1
    }));
    Ok(())
}

#[tokio::test]
async fn second_matching_experience_promotes_profile_fact_to_active() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "please produce a concise implementation plan".to_owned(),
        )
        .await?;
    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "another concise implementation plan please".to_owned(),
        )
        .await?;

    let facts = service
        .learning()
        .list_profile_facts(Some("ACTIVE".to_owned()), 16)
        .await?;
    let fact = facts
        .iter()
        .find(|fact| fact.profile_key == "preference.output.concise_plans")
        .expect("active concise plan profile");
    assert_eq!(fact.kind, "PREFERENCE");
    assert_eq!(fact.scope, "USER");
    assert!(fact.confidence >= 70);
    assert_eq!(fact.stable_evidence_count, 2);
    assert!(fact.explanation.contains("source experience"));
    Ok(())
}

#[tokio::test]
async fn approval_denied_experience_creates_risk_candidate_but_does_not_remember_approval(
) -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    let submitted = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "approval:deploy prod".to_owned(),
        )
        .await?;
    let approval_id = submitted.approval_request_id.expect("approval id");

    service
        .task()
        .respond_approval(approval_id, "deny".to_owned(), "too risky".to_owned())
        .await?;

    let facts = service.learning().list_profile_facts(None, 16).await?;
    assert!(facts
        .iter()
        .any(|fact| fact.kind == "RISK" && fact.state == "CANDIDATE"));
    assert!(service.task().list_remembered_approvals().await?.is_empty());
    Ok(())
}

#[tokio::test]
async fn disabled_profile_fact_stays_excluded_after_another_matching_experience() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "please produce a concise implementation plan".to_owned(),
        )
        .await?;
    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "another concise implementation plan please".to_owned(),
        )
        .await?;

    let fact = service
        .learning()
        .list_profile_facts(Some("ACTIVE".to_owned()), 16)
        .await?
        .into_iter()
        .find(|fact| fact.profile_key == "preference.output.concise_plans")
        .expect("active fact");
    service
        .learning()
        .disable_profile_fact(fact.profile_fact_id, "operator disabled".to_owned())
        .await?;

    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "yet another concise implementation plan please".to_owned(),
        )
        .await?;

    let captured = service
        .submit_prompt_and_capture_messages(started.session_id, "use my preferences".to_owned())
        .await?;
    assert!(!captured[0].content.contains("ACTIVE PROFILE FACTS"));
    Ok(())
}

#[tokio::test]
async fn profile_store_recall_failure_degrades_context_but_completes_turn() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_profile_recall_failing()
        .await?;
    let started = service.session().start_session().await?;

    let reply = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "hello degraded profile".to_owned(),
        )
        .await?;
    let diagnostics = service
        .session()
        .inspect_session(started.session_id, 0, 16)
        .await?;

    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert_eq!(
        diagnostics.profile_context_state.as_deref(),
        Some("DEGRADED")
    );
    assert_eq!(diagnostics.profile_context_count, Some(0));
    Ok(())
}

#[tokio::test]
async fn approved_profile_learning_intent_routes_to_profile_fact() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    service
        .session()
        .submit_prompt(
            started.session_id,
            "remember that I prefer concise implementation plans".to_owned(),
        )
        .await?;
    let intent = service
        .learning()
        .list_learning_intents("default".to_owned(), Some("PENDING_REVIEW".to_owned()), 20)
        .await?
        .into_iter()
        .find(|intent| intent.kind == "PROFILE_FACT_UPDATE")
        .expect("profile intent");
    let approved = service
        .learning()
        .review_learning_intent(
            intent.learning_intent_id,
            "APPROVED".to_owned(),
            "operator".to_owned(),
            "stable preference".to_owned(),
        )
        .await?
        .expect("approved");

    let routed = service
        .learning()
        .route_learning_intent(
            approved.learning_intent_id,
            "operator".to_owned(),
            "route profile fact".to_owned(),
        )
        .await?
        .expect("routed");

    assert_eq!(routed.review_state, "ROUTED");
    assert_eq!(
        routed.route_result.as_ref().expect("route result").target,
        "PROFILE_FACT"
    );
    let facts = service.learning().list_profile_facts(None, 20).await?;
    assert!(facts
        .iter()
        .any(|fact| fact.profile_key == "preference.output.concise_plans"));
    Ok(())
}
