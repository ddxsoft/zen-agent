use anyhow::Result;

#[tokio::test]
async fn repeated_successful_experiences_create_needs_review_skill_candidate() -> Result<()> {
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let session = app.session().start_session().await?;

    app.session()
        .submit_prompt(
            session.session_id.clone(),
            "Create a concise implementation plan for cargo test validation".to_owned(),
        )
        .await?;
    app.session()
        .submit_prompt(
            session.session_id.clone(),
            "Create a concise implementation plan for workspace validation".to_owned(),
        )
        .await?;

    let candidates = app
        .learning()
        .list_skill_candidates(Some("NEEDS_REVIEW".to_owned()), 20)
        .await?;
    assert_eq!(candidates.len(), 1);
    let candidate = &candidates[0];
    assert_eq!(candidate.state, "NEEDS_REVIEW");
    assert_eq!(candidate.risk_label, "LOW");
    assert!(candidate.confidence >= 70);
    assert!(
        candidate
            .source_links
            .iter()
            .filter(|s| s.source_kind == "EXPERIENCE_RECORD")
            .count()
            >= 2
    );
    Ok(())
}

#[tokio::test]
async fn approval_denied_candidate_is_high_risk_and_review_only() -> Result<()> {
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let session = app.session().start_session().await?;
    let result = app
        .session()
        .submit_prompt(
            session.session_id.clone(),
            "approval:deploy prod".to_owned(),
        )
        .await?;
    let approval_id = result.approval_request_id.expect("approval request");
    app.task()
        .respond_approval(
            approval_id,
            "deny".to_owned(),
            "Do not deploy that".to_owned(),
        )
        .await?;

    let candidates = app.learning().list_skill_candidates(None, 20).await?;
    assert!(candidates.iter().any(|candidate| {
        candidate.risk_label == "HIGH"
            && matches!(candidate.state.as_str(), "PROPOSED" | "NEEDS_REVIEW")
    }));
    Ok(())
}

#[tokio::test]
async fn approved_skill_learning_intent_routes_to_review_needed_candidate() -> Result<()> {
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let session = app.session().start_session().await?;
    app.session()
        .submit_prompt(
            session.session_id,
            "propose skill candidate learning intent".to_owned(),
        )
        .await?;
    let intent = app
        .learning()
        .list_learning_intents("default".to_owned(), Some("PENDING_REVIEW".to_owned()), 20)
        .await?
        .into_iter()
        .find(|intent| intent.kind == "SKILL_CANDIDATE")
        .expect("skill intent");
    let approved = app
        .learning()
        .review_learning_intent(
            intent.learning_intent_id,
            "APPROVED".to_owned(),
            "operator".to_owned(),
            "candidate workflow".to_owned(),
        )
        .await?
        .expect("approved");

    let routed = app
        .learning()
        .route_learning_intent(
            approved.learning_intent_id,
            "operator".to_owned(),
            "route skill candidate".to_owned(),
        )
        .await?
        .expect("routed");

    assert_eq!(routed.review_state, "ROUTED");
    assert_eq!(
        routed.route_result.as_ref().expect("route result").target,
        "SKILL_CANDIDATE"
    );
    let candidates = app
        .learning()
        .list_skill_candidates(Some("NEEDS_REVIEW".to_owned()), 20)
        .await?;
    assert!(candidates.iter().any(|candidate| {
        candidate.dedupe_key == "skill-candidate:learning-intent:concise-review-workflow:LOW"
            && candidate.state == "NEEDS_REVIEW"
    }));
    let active_skills = app
        .learning()
        .list_skill_registry_entries(Some("ACTIVE".to_owned()), 20)
        .await?;
    assert!(active_skills.is_empty());
    Ok(())
}
