use anyhow::Result;
use uuid::Uuid;
use zen_agent_app::CreateStewardshipGoalRequest;

#[tokio::test]
async fn prompt_sections_redact_raw_secret_like_values() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite().build_memory_aware().await?;
    let started = service.session().start_session().await?;
    let raw_values = [
        "sk-live-m3-secret",
        "api_key=m3-secret-value",
        "token=m3-secret-value",
        "secret=m3-secret-value",
    ];
    service.memory()
        .remember_workspace_memory(
            started.workspace_id.clone(),
            "redaction".to_owned(),
            raw_values.join(" "),
        )
        .await?;

    let captured = service
        .submit_prompt_and_capture_messages(started.session_id, "redaction".to_owned())
        .await?;
    for value in raw_values {
        assert!(!captured[0].content.contains(value));
    }
    assert!(captured[0].content.contains("[REDACTED]"));
    Ok(())
}

#[tokio::test]
async fn submit_prompt_injects_user_workspace_and_session_memory_into_system_context() -> Result<()>
{
    let service = zen_agent_app::RuntimeTestBuilder::sqlite().build_memory_aware().await?;
    let started = service.session().start_session().await?;

    service.memory()
        .remember_user_memory("user-name".to_owned(), "The user is ddxso.".to_owned())
        .await?;
    service.memory()
        .remember_workspace_memory(
            started.workspace_id.clone(),
            "workspace".to_owned(),
            "This repository is zen-agent.".to_owned(),
        )
        .await?;
    service.memory()
        .remember_session_memory(
            started.session_id.clone(),
            None,
            "current-focus".to_owned(),
            "Current milestone is p4-m1.".to_owned(),
        )
        .await?;

    let captured = service
        .submit_prompt_and_capture_messages(
            started.session_id,
            "Use ddxso zen-agent p4-m1 memory context.".to_owned(),
        )
        .await?;

    assert!(captured[0].content.contains("USER MEMORY"));
    assert!(captured[0].content.contains("WORKSPACE MEMORY"));
    assert!(captured[0].content.contains("SESSION MEMORY"));
    Ok(())
}

#[tokio::test]
async fn submit_prompt_selectively_recalls_user_workspace_memory_and_preserves_session_memory(
) -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite().build_memory_aware().await?;
    let started = service.session().start_session().await?;

    service.memory()
        .remember_user_memory(
            "output-preference".to_owned(),
            "Prefer concise implementation plans with verification commands.".to_owned(),
        )
        .await?;
    service.memory()
        .remember_workspace_memory(
            started.workspace_id.clone(),
            "unrelated-travel".to_owned(),
            "Favorite city is Paris.".to_owned(),
        )
        .await?;
    service.memory()
        .remember_session_memory(
            started.session_id.clone(),
            None,
            "current-thread".to_owned(),
            "The current session is working on M2 prompt recall.".to_owned(),
        )
        .await?;

    let captured = service
        .submit_prompt_and_capture_messages(
            started.session_id,
            "Please produce concise implementation plans for M2 prompt recall.".to_owned(),
        )
        .await?;

    assert!(captured[0]
        .content
        .contains("Prefer concise implementation plans"));
    assert!(captured[0]
        .content
        .contains("The current session is working on M2 prompt recall"));
    assert!(!captured[0].content.contains("Favorite city is Paris"));

    Ok(())
}

#[tokio::test]
async fn context_service_gathers_existing_prompt_inputs_without_regression() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite().build_memory_aware().await?;
    let started = service.session().start_session().await?;

    service.memory()
        .remember_user_memory("pref".to_owned(), "Prefer concise plans.".to_owned())
        .await?;
    service.memory()
        .remember_workspace_memory(
            started.workspace_id.clone(),
            "repo".to_owned(),
            "This repository is zen-agent.".to_owned(),
        )
        .await?;
    service.memory()
        .remember_session_memory(
            started.session_id.clone(),
            None,
            "focus".to_owned(),
            "Current milestone is v0.8.0-m1.".to_owned(),
        )
        .await?;

    let snapshot = service
        .build_prompt_context_snapshot_for_test(
            started.session_id.clone(),
            "Use concise zen-agent v0.8.0-m1 memory context.",
        )
        .await?;

    let system = &snapshot.messages[0].content;
    assert!(system.contains("USER MEMORY"));
    assert!(system.contains("WORKSPACE MEMORY"));
    assert!(system.contains("SESSION MEMORY"));
    assert_eq!(snapshot.memory_recall_state, "ok");
    assert_eq!(snapshot.memory_recall_note, "used_selective");
    Ok(())
}

#[tokio::test]
async fn submit_prompt_emits_memory_recall_and_context_pressure_trace() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite().build_memory_aware().await?;
    let started = service.session().start_session().await?;

    service.memory()
        .remember_user_memory("preference".to_owned(), "Prefer concise plans.".to_owned())
        .await?;
    service.memory()
        .remember_workspace_memory(
            started.workspace_id.clone(),
            "repo".to_owned(),
            "This repository is zen-agent.".to_owned(),
        )
        .await?;

    service.session()
        .submit_prompt(
            started.session_id.clone(),
            "Use concise zen-agent memory context.".to_owned(),
        )
        .await?;
    let diagnostics = service.session().inspect_session(started.session_id, 0, 16).await?;

    let context_event = diagnostics
        .runtime_events
        .iter()
        .find(|event| event.event_kind == "ContextSignalEmitted")
        .expect("context event");

    assert!(context_event
        .payload_json
        .contains("\"used_context_units\":"));
    assert!(!context_event
        .payload_json
        .contains("\"used_context_units\":0"));
    assert!(context_event.payload_json.contains("memory=2"));
    assert!(context_event.payload_json.contains("memory_recall=ok"));
    assert!(context_event.payload_json.contains("memory_recall_count=2"));
    assert!(context_event
        .payload_json
        .contains("memory_recall_note=used_selective"));
    Ok(())
}

#[tokio::test]
async fn memory_recall_empty_context_is_explained_as_skipped() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite().build_memory_aware().await?;
    let started = service.session().start_session().await?;

    service.session()
        .submit_prompt(
            started.session_id.clone(),
            "hello without memory".to_owned(),
        )
        .await?;

    let diagnostics = service.session().inspect_session(started.session_id, 0, 16).await?;
    assert_eq!(diagnostics.memory_recall_state.as_deref(), Some("SKIPPED"));
    assert_eq!(diagnostics.memory_recall_count, Some(0));
    assert!(diagnostics.runtime_events.iter().any(|event| {
        event.event_kind == "ContextSignalEmitted"
            && event.payload_json.contains("memory_recall=skipped")
            && event
                .payload_json
                .contains("memory_recall_note=no_recall_matches")
    }));
    Ok(())
}

#[tokio::test]
async fn submit_prompt_with_unmatched_cross_scope_memory_skips_memory_without_blocking(
) -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite().build_memory_aware().await?;
    let started = service.session().start_session().await?;

    service.memory()
        .remember_user_memory(
            "unrelated-preference".to_owned(),
            "Always discuss archive naming conventions.".to_owned(),
        )
        .await?;

    let captured = service
        .submit_prompt_and_capture_messages(
            started.session_id.clone(),
            "Explain the current runtime health status.".to_owned(),
        )
        .await?;

    assert!(!captured[0]
        .content
        .contains("Always discuss archive naming conventions"));

    let diagnostics = service.session().inspect_session(started.session_id, 0, 16).await?;
    assert_eq!(diagnostics.memory_recall_state.as_deref(), Some("SKIPPED"));
    assert_eq!(diagnostics.memory_recall_count, Some(0));

    Ok(())
}

#[tokio::test]
async fn memory_recall_diagnostics_explain_selected_memory_without_raw_content() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite().build_memory_aware().await?;
    let started = service.session().start_session().await?;
    service.memory()
        .remember_user_memory(
            "Output preference".to_owned(),
            "Prefer concise implementation plans token=raw-token".to_owned(),
        )
        .await?;

    service.session()
        .submit_prompt(
            started.session_id.clone(),
            "Please use concise implementation plans.".to_owned(),
        )
        .await?;
    let diagnostics = service.session().inspect_session(started.session_id, 0, 32).await?;

    let summary = diagnostics
        .latest_memory_recall_summary
        .as_deref()
        .expect("memory recall summary");
    assert!(summary.contains("scope=USER"));
    assert!(summary.contains("reason="));
    assert!(summary.contains("score="));
    assert!(summary.contains("terms=concise"));
    assert!(!summary.contains("Prefer concise implementation plans"));
    assert!(!summary.contains("raw-token"));
    Ok(())
}

#[tokio::test]
async fn memory_recall_failure_does_not_block_current_turn() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite().build_memory_recall_failing().await?;
    let started = service.session().start_session().await?;

    let submitted = service.session()
        .submit_prompt(
            started.session_id.clone(),
            "hello despite memory failure".to_owned(),
        )
        .await?;

    assert_eq!(submitted.task_lifecycle_state, "COMPLETED");
    let diagnostics = service.session().inspect_session(started.session_id, 0, 16).await?;
    assert!(diagnostics
        .runtime_events
        .iter()
        .any(|event| event.event_kind == "ContextSignalEmitted"
            && event.payload_json.contains("memory_recall=degraded")));
    Ok(())
}

#[tokio::test]
async fn long_session_uses_projection_and_continues_when_memory_recall_degrades() -> Result<()> {
    let db_url = temp_sqlite_database_url("v031-m2-long-session-memory-degraded");
    let service = zen_agent_app::RuntimeTestBuilder::sqlite().with_database_url(&db_url).build_memory_aware().await?;
    let started = service.session().start_session().await?;

    for turn in 0..6 {
        service.session()
            .submit_prompt(started.session_id.clone(), format!("turn-{turn}"))
            .await?;
    }
    drop(service);

    let degraded =
        zen_agent_app::RuntimeTestBuilder::sqlite().with_database_url(&db_url).build_memory_recall_failing().await?;
    let captured = degraded
        .submit_prompt_and_capture_messages(started.session_id.clone(), "follow-up".to_owned())
        .await?;

    assert!(captured[0].content.contains("COMPRESSED CONTEXT"));
    assert!(captured[0].content.contains("projection=persisted"));

    let diagnostics = degraded.session().inspect_session(started.session_id, 0, 64).await?;
    assert_eq!(diagnostics.memory_recall_state.as_deref(), Some("DEGRADED"));
    assert_eq!(
        diagnostics.recovery_projection_state.as_deref(),
        Some("PERSISTED")
    );
    assert!(diagnostics.runtime_events.iter().any(|event| {
        event.event_kind == "ContextSignalEmitted"
            && event
                .payload_json
                .contains("memory_recall_note=fallback_without_memory")
    }));
    Ok(())
}

#[tokio::test]
async fn memory_write_session_lookup_failure_remains_terminal() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite().build_memory_aware().await?;
    let started = service.session().start_session().await?;
    let submitted = service.session()
        .submit_prompt(started.session_id, "hello".to_owned())
        .await?;

    let error = service.memory()
        .attempt_session_memory_write_for_test(
            Uuid::new_v4().to_string(),
            submitted.task_id,
            "post-turn".to_owned(),
            "content".to_owned(),
        )
        .await
        .expect_err("missing session should be terminal");

    assert!(error.to_string().contains("session not found"));
    Ok(())
}

#[tokio::test]
async fn memory_create_redacts_secret_like_values_before_persistence() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite().build_memory_aware().await?;

    let stored = service
        .memory()
        .remember_user_memory(
            "api_key=raw-title".to_owned(),
            "Use sk-live-m3-secret token=raw-token secret=raw-secret".to_owned(),
        )
        .await?;

    assert!(stored.title.contains("api_key=[REDACTED]"));
    assert!(stored.content.contains("[REDACTED]"));
    assert!(!stored.content.contains("sk-live-m3-secret"));
    assert!(!stored.content.contains("raw-token"));
    assert!(!stored.content.contains("raw-secret"));
    Ok(())
}

#[tokio::test]
async fn memory_evidence_ingest_redacts_secret_like_values_before_persistence() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite().build_memory_aware().await?;
    let started = service.session().start_session().await?;

    let evidence = service
        .memory()
        .ingest_memory_evidence_for_test(
            started.session_id,
            None,
            "tool output token=raw-token sk-live-m3-secret".to_owned(),
        )
        .await?;

    assert!(evidence.normalized_content.contains("[REDACTED]"));
    assert!(!evidence.normalized_content.contains("raw-token"));
    assert!(!evidence.normalized_content.contains("sk-live-m3-secret"));
    assert_eq!(evidence.review_state, "ACCEPTED");
    assert_eq!(evidence.lifecycle_state, "ADMITTED");
    Ok(())
}

#[tokio::test]
async fn tool_output_projection_ingests_admitted_bounded_memory_evidence() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite().build_memory_aware().await?;
    let started = service.session().start_session().await?;

    service.session()
        .submit_prompt(
            started.session_id.clone(),
            "use a tool to echo hello".to_owned(),
        )
        .await?;

    let chunks = service.memory()
        .list_memory_evidence_for_session(started.session_id.clone(), 10)
        .await?;
    assert!(chunks.iter().any(|chunk| {
        chunk.source_kind == "TOOL_OUTPUT_PROJECTION"
            && chunk.lifecycle_state == "ADMITTED"
            && chunk.review_state == "ACCEPTED"
            && chunk.normalized_content.contains("hello")
            && chunk.normalized_content.len() <= 1200
    }));
    Ok(())
}

#[tokio::test]
async fn learning_intent_route_result_ingests_memory_evidence_source() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite().build_memory_aware().await?;
    let started = service.session().start_session().await?;

    service.session()
        .submit_prompt(
            started.session_id.clone(),
            "remember that I prefer concise implementation plans".to_owned(),
        )
        .await?;
    let intent = service.learning()
        .list_learning_intents(
            started.workspace_id.clone(),
            Some("PENDING_REVIEW".to_owned()),
            10,
        )
        .await?
        .into_iter()
        .next()
        .expect("learning intent");
    let approved = service.learning()
        .review_learning_intent(
            intent.learning_intent_id,
            "APPROVED".to_owned(),
            "operator".to_owned(),
            "approve for memory evidence".to_owned(),
        )
        .await?
        .expect("approved");
    service.learning()
        .route_learning_intent(
            approved.learning_intent_id,
            "operator".to_owned(),
            "route to profile".to_owned(),
        )
        .await?;

    let chunks = service.memory()
        .list_memory_evidence_for_session(started.session_id, 10)
        .await?;
    assert!(chunks.iter().any(|chunk| {
        chunk.source_kind == "LEARNING_INTENT_ROUTE_RESULT"
            && chunk.normalized_content.contains("PROFILE_FACT")
    }));
    Ok(())
}

#[tokio::test]
async fn malformed_or_empty_source_is_dropped_not_injected() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite().build_memory_aware().await?;
    let started = service.session().start_session().await?;
    let goal = service.stewardship()
        .create_stewardship_goal(CreateStewardshipGoalRequest {
            title: "Dropped evidence".to_owned(),
            success_criteria: "Dropped evidence stays out of prompt.".to_owned(),
            stewardship_scope: "memory evidence".to_owned(),
        })
        .await?;

    let dropped = service.memory()
        .ingest_memory_evidence_for_test(
            started.session_id.clone(),
            Some(goal.goal_id.clone()),
            "   \n\n\t  ".to_owned(),
        )
        .await?;
    assert_eq!(dropped.lifecycle_state, "DROPPED");

    let chunks = service.memory()
        .list_memory_evidence_for_session(started.session_id.clone(), 10)
        .await?;
    assert!(chunks
        .iter()
        .all(|chunk| chunk.chunk_id != dropped.chunk_id));

    let captured = service
        .submit_prompt_and_capture_messages(started.session_id, "hello".to_owned())
        .await?;
    assert!(!captured[0].content.contains("MEMORY EVIDENCE SUMMARY"));
    Ok(())
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}
