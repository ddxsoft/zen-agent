use anyhow::Result;

#[tokio::test]
async fn terminal_success_creates_extracted_experience_record() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    let submitted = service
        .session()
        .submit_prompt(started.session_id.clone(), "hello learning".to_owned())
        .await?;

    let experience = service
        .learning()
        .get_experience_record_for_task(submitted.task_id.clone())
        .await?
        .expect("experience record");

    assert_eq!(experience.task_id, submitted.task_id);
    assert_eq!(experience.session_id, started.session_id);
    assert_eq!(experience.outcome, "SUCCEEDED");
    assert_eq!(experience.extraction_status, "EXTRACTED");
    assert!(experience.source_first_sequence_no >= 1);
    assert!(experience.source_last_sequence_no >= experience.source_first_sequence_no);
    assert!(experience.summary.contains("SUCCEEDED"));
    assert!(experience
        .signals
        .iter()
        .any(|signal| signal == "task_succeeded"));
    Ok(())
}

#[tokio::test]
async fn terminal_tool_failure_creates_failed_experience_record_without_hiding_runtime_failure(
) -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    let err = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "please call a failing tool".to_owned(),
        )
        .await
        .expect_err("tool failure should still be returned to caller");
    assert!(err.to_string().contains("missing field"));

    let session = service
        .session()
        .get_session(started.session_id.clone())
        .await?
        .expect("session");
    let task_id = session.latest_task_id.expect("latest task");
    let experience = service
        .learning()
        .get_experience_record_for_task(task_id.clone())
        .await?
        .expect("experience record");

    assert_eq!(experience.task_id, task_id);
    assert_eq!(experience.outcome, "FAILED");
    assert_eq!(experience.extraction_status, "EXTRACTED");
    assert!(experience
        .signals
        .iter()
        .any(|signal| signal == "task_failed"));
    assert!(experience
        .signals
        .iter()
        .any(|signal| signal == "tool_failed"));

    let diagnostics = service
        .session()
        .inspect_session(started.session_id, 0, 16)
        .await?;
    assert_eq!(diagnostics.latest_tool_outcome.as_deref(), Some("FAILED"));
    Ok(())
}

#[tokio::test]
async fn repeated_inspection_does_not_duplicate_experience_record_for_task() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    let submitted = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "hello idempotent learning".to_owned(),
        )
        .await?;

    let first = service
        .learning()
        .get_experience_record_for_task(submitted.task_id.clone())
        .await?;
    service
        .session()
        .inspect_session(started.session_id.clone(), 0, 16)
        .await?;
    let second = service
        .learning()
        .get_experience_record_for_task(submitted.task_id.clone())
        .await?;

    assert_eq!(first, second);
    let records = service
        .learning()
        .list_experience_records_for_session(started.session_id, 8)
        .await?;
    assert_eq!(records.len(), 1);
    Ok(())
}

#[tokio::test]
async fn canceled_task_creates_abandoned_experience_record() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    let waiting = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "approval:deploy prod".to_owned(),
        )
        .await?;

    service
        .task()
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "deny".to_owned(),
            "not safe".to_owned(),
        )
        .await?;

    let experience = service
        .learning()
        .get_experience_record_for_task(waiting.task_id)
        .await?
        .expect("experience record");
    assert_eq!(experience.outcome, "ABANDONED");
    assert!(experience
        .signals
        .iter()
        .any(|signal| signal == "approval_denied"));
    Ok(())
}

#[tokio::test]
async fn terminal_task_creates_learning_intent_from_self_improvement_proposal() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "remember that I prefer concise implementation plans".to_owned(),
        )
        .await?;

    let intents = service
        .learning()
        .list_learning_intents("default".to_owned(), Some("PENDING_REVIEW".to_owned()), 20)
        .await?;

    assert!(intents.iter().any(|intent| {
        intent.kind == "PROFILE_FACT_UPDATE"
            && intent
                .proposed_content
                .contains("concise implementation plans")
            && intent.review_state == "PENDING_REVIEW"
    }));
    Ok(())
}

#[tokio::test]
async fn operator_can_approve_pending_learning_intent() -> Result<()> {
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
        .next()
        .expect("pending intent");

    let reviewed = service
        .learning()
        .review_learning_intent(
            intent.learning_intent_id,
            "APPROVED".to_owned(),
            "operator".to_owned(),
            "stable preference".to_owned(),
        )
        .await?
        .expect("reviewed intent");

    assert_eq!(reviewed.review_state, "APPROVED");
    Ok(())
}

#[tokio::test]
async fn operator_can_reject_learning_intent_without_routing() -> Result<()> {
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
        .next()
        .expect("pending intent");

    let rejected = service
        .learning()
        .review_learning_intent(
            intent.learning_intent_id,
            "REJECTED".to_owned(),
            "operator".to_owned(),
            "not durable".to_owned(),
        )
        .await?
        .expect("rejected intent");

    assert_eq!(rejected.review_state, "REJECTED");
    assert!(rejected.route_result.is_none());
    Ok(())
}

#[tokio::test]
async fn high_risk_learning_intent_cannot_route_without_review() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    service
        .session()
        .submit_prompt(
            started.session_id,
            "propose high risk learning intent".to_owned(),
        )
        .await?;
    let intent = service
        .learning()
        .list_learning_intents("default".to_owned(), Some("PENDING_REVIEW".to_owned()), 20)
        .await?
        .into_iter()
        .find(|intent| intent.risk_label == "HIGH")
        .expect("high risk pending intent");

    let err = service
        .learning()
        .route_learning_intent(
            intent.learning_intent_id,
            "operator".to_owned(),
            "should not route".to_owned(),
        )
        .await
        .expect_err("pending high-risk intent must not route");
    assert!(err
        .to_string()
        .contains("only approved learning intents can route"));
    Ok(())
}

#[tokio::test]
async fn approved_skill_candidate_learning_intent_route_redacts_secret_like_values_before_write(
) -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    service
        .session()
        .submit_prompt(
            started.session_id,
            "propose skill candidate learning intent".to_owned(),
        )
        .await?;
    let intent = service
        .learning()
        .list_learning_intents("default".to_owned(), Some("PENDING_REVIEW".to_owned()), 20)
        .await?
        .into_iter()
        .find(|intent| intent.kind == "SKILL_CANDIDATE")
        .expect("skill candidate intent");

    service
        .learning()
        .review_learning_intent(
            intent.learning_intent_id.clone(),
            "APPROVED".to_owned(),
            "operator".to_owned(),
            "approved".to_owned(),
        )
        .await?;
    service
        .learning()
        .route_learning_intent(
            intent.learning_intent_id,
            "operator".to_owned(),
            "route token=raw-route-token sk-live-m3-secret".to_owned(),
        )
        .await?;

    let candidates = service
        .learning()
        .list_skill_candidates(Some("NEEDS_REVIEW".to_owned()), 10)
        .await?;
    let rendered = format!("{candidates:?}");
    assert!(rendered.contains("[REDACTED]"));
    assert!(!rendered.contains("raw-route-token"));
    assert!(!rendered.contains("sk-live-m3-secret"));
    Ok(())
}
