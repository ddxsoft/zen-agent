use anyhow::Result;

#[tokio::test]
async fn repeated_successful_experiences_create_needs_review_skill_candidate() -> Result<()> {
    let app = zen_agent_app::build_sqlite_backed_app_service().await?;
    let session = app.start_session().await?;

    app.submit_prompt(
        session.session_id.clone(),
        "Create a concise implementation plan for cargo test validation".to_owned(),
    )
    .await?;
    app.submit_prompt(
        session.session_id.clone(),
        "Create a concise implementation plan for workspace validation".to_owned(),
    )
    .await?;

    let candidates = app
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
    let app = zen_agent_app::build_sqlite_backed_app_service().await?;
    let session = app.start_session().await?;
    let result = app
        .submit_prompt(
            session.session_id.clone(),
            "approval:deploy prod".to_owned(),
        )
        .await?;
    let approval_id = result.approval_request_id.expect("approval request");
    app.respond_approval(
        approval_id,
        "deny".to_owned(),
        "Do not deploy that".to_owned(),
    )
    .await?;

    let candidates = app.list_skill_candidates(None, 20).await?;
    assert!(candidates.iter().any(|candidate| {
        candidate.risk_label == "HIGH"
            && matches!(candidate.state.as_str(), "PROPOSED" | "NEEDS_REVIEW")
    }));
    Ok(())
}
