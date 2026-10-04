use anyhow::Result;
use zen_agent_app::{sanitize_context_diagnostic_note_for_test, RuntimeTestBuilder};

#[tokio::test]
async fn archivist_scheduler_does_not_use_another_sessions_high_cursor() -> Result<()> {
    use zen_agent_domain::*;
    use zen_agent_ports::{MemoryDepositionStorePort, RuntimeEventStorePort};
    let directory = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}",
        directory
            .path()
            .join("sessions.sqlite")
            .to_string_lossy()
            .replace('\\', "/")
    );
    let policy = MemoryDepositionPolicy {
        enabled: true,
        archivist_mode: MemoryArchivistMode::Deterministic,
        preset: MemoryArchivistPreset::Threshold,
        archivist_trigger: MemoryArchivistTrigger::Threshold,
        thresholds: MemoryArchivistThresholds {
            enabled: true,
            turn_count: 10_000,
            tool_call_count: 0,
            context_pressure_basis_points: 0,
            min_token_growth: 1,
            min_tool_calls: 0,
            min_turns_between: 1,
            max_source_events: 4096,
            ..Default::default()
        },
        max_source_events: 4096,
        ..Default::default()
    };
    let runtime = RuntimeTestBuilder::sqlite()
        .with_database_url(&url)
        .with_memory_deposition_policy(policy)
        .build_memory_aware()
        .await?;
    let a = runtime.session().start_session().await?;
    let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&url).await?;
    let session_a = SessionId(uuid::Uuid::parse_str(&a.session_id)?);
    // Use actual session events and a production background extraction, not a planted cursor.
    for _ in 0..1200 {
        store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(uuid::Uuid::new_v4()),
                session_id: session_a.clone(),
                sequence_no: 0,
                event_kind: RuntimeEventKind::AssistantTurnCompleted,
                payload_json: "{}".to_owned(),
                recorded_at: time::OffsetDateTime::now_utc(),
            })
            .await?;
    }
    runtime
        .task()
        .enqueue_memory_archivist_for_test(a.session_id.clone(), a.workspace_id.clone())
        .await?;
    runtime
        .task()
        .run_due_background_jobs_once(time::OffsetDateTime::now_utc())
        .await?;
    let progress_a = store
        .get_memory_archivist_progress(&a.workspace_id, &session_a)
        .await?
        .unwrap();
    assert!(progress_a.scanned_through_sequence >= 1200);
    let b = runtime.session().start_session().await?;
    runtime
        .session()
        .submit_prompt(
            b.session_id.clone(),
            "Decision: session B's new fact".to_owned(),
        )
        .await?;
    runtime
        .task()
        .run_due_background_jobs_once(time::OffsetDateTime::now_utc())
        .await?;
    runtime
        .task()
        .run_due_background_jobs_once(time::OffsetDateTime::now_utc())
        .await?;
    let candidates = runtime
        .memory()
        .list_latest_memory_deposition_candidates_for_test(&b.workspace_id, 20)
        .await?;
    assert!(candidates
        .iter()
        .any(|c| c.content_preview == "Decision: session B's new fact"));
    let progress_b = store
        .get_memory_archivist_progress(
            &b.workspace_id,
            &SessionId(uuid::Uuid::parse_str(&b.session_id)?),
        )
        .await?
        .unwrap();
    assert!(progress_b.scanned_through_sequence > 0 && progress_b.scanned_through_sequence < 1200);
    assert_eq!(
        store
            .get_memory_archivist_progress(&a.workspace_id, &session_a)
            .await?,
        Some(progress_a)
    );
    Ok(())
}

#[tokio::test]
async fn archivist_small_pages_keep_provenance_and_resume_without_new_turns() -> Result<()> {
    use zen_agent_domain::*;
    use zen_agent_ports::MemoryDepositionStorePort;
    let directory = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}",
        directory
            .path()
            .join("small-pages.sqlite")
            .to_string_lossy()
            .replace('\\', "/")
    );
    let runtime = RuntimeTestBuilder::sqlite()
        .with_database_url(&url)
        .with_memory_deposition_policy(MemoryDepositionPolicy {
            enabled: true,
            archivist_mode: MemoryArchivistMode::Deterministic,
            max_source_events: 1,
            auto_accept_kinds: vec![MemoryDepositionKind::Preference],
            ..Default::default()
        })
        .build_memory_aware()
        .await?;
    let session = runtime.session().start_session().await?;
    runtime
        .session()
        .submit_prompt_from_ingress(
            zen_agent_app::SubmitPromptInput {
                session_id: session.session_id.clone(),
                turn_id: None,
                prompt_text: "I prefer complete source provenance".to_owned(),
                skill_names: vec![],
            },
            zen_agent_app::TrustedIngressContext::local_loopback_control_plane(
                "127.0.0.1:50051".parse()?,
                Some("127.0.0.1:50052".parse()?),
            )?,
        )
        .await?;
    runtime
        .task()
        .enqueue_memory_archivist_for_test(session.session_id.clone(), session.workspace_id.clone())
        .await?;
    let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&url).await?;
    let session_id = SessionId(uuid::Uuid::parse_str(&session.session_id)?);
    let mut completed = false;
    for _ in 0..100 {
        runtime
            .task()
            .run_due_background_jobs_once(time::OffsetDateTime::now_utc())
            .await?;
        let progress = store
            .get_memory_archivist_progress(&session.workspace_id, &session_id)
            .await?
            .unwrap();
        if progress.pending_through_sequence.is_none() {
            completed = true;
            break;
        }
    }
    assert!(completed, "pending window did not resume");
    let candidates = runtime
        .memory()
        .list_latest_memory_deposition_candidates_for_test(&session.workspace_id, 20)
        .await?;
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].state, MemoryDepositionState::Accepted);
    assert_eq!(candidates[0].scope, MemoryScope::User);
    Ok(())
}

#[tokio::test]
async fn archivist_budget_repeated_candidates_do_not_starve_a_later_new_candidate() -> Result<()> {
    use zen_agent_domain::*;
    use zen_agent_ports::RuntimeEventStorePort;
    let directory = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}",
        directory
            .path()
            .join("budget.sqlite")
            .to_string_lossy()
            .replace('\\', "/")
    );
    let runtime = RuntimeTestBuilder::sqlite()
        .with_database_url(&url)
        .with_memory_deposition_policy(MemoryDepositionPolicy {
            enabled: true,
            archivist_mode: MemoryArchivistMode::Deterministic,
            max_candidates: 8,
            ..Default::default()
        })
        .build_memory_aware()
        .await?;
    let session = runtime.session().start_session().await?;
    let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&url).await?;
    for index in 0..9 {
        store.append_event(RuntimeEventRecord { event_id: RuntimeEventId(uuid::Uuid::new_v4()),
            session_id: SessionId(uuid::Uuid::parse_str(&session.session_id)?), sequence_no: 0,
            event_kind: RuntimeEventKind::UserPromptSubmitted,
            payload_json: serde_json::json!({"prompt_text": if index < 8 { "Decision: repeated" } else { "Decision: ninth new fact" }}).to_string(),
            recorded_at: time::OffsetDateTime::now_utc(), }).await?;
    }
    runtime
        .memory()
        .run_memory_archivist_for_test(session.workspace_id.clone(), Some(session.session_id))
        .await?;
    let candidates = runtime
        .memory()
        .list_latest_memory_deposition_candidates_for_test(&session.workspace_id, 20)
        .await?;
    assert!(candidates
        .iter()
        .any(|c| c.content_preview == "Decision: ninth new fact"));
    Ok(())
}

#[test]
fn redaction_is_idempotent_for_an_already_redacted_bearer() {
    let value = "Authorization: Bearer [REDACTED]";
    let once = sanitize_context_diagnostic_note_for_test(value);
    assert_eq!(once, "Authorization: [REDACTED]");
    assert_eq!(sanitize_context_diagnostic_note_for_test(&once), once);
}

#[tokio::test]
async fn archivist_source_accepts_only_verified_complete_direct_preferences() -> Result<()> {
    use zen_agent_domain::*;
    let runtime = RuntimeTestBuilder::sqlite()
        .with_memory_deposition_policy(MemoryDepositionPolicy {
            enabled: true,
            archivist_mode: MemoryArchivistMode::Deterministic,
            auto_accept_kinds: vec![MemoryDepositionKind::Preference],
            ..Default::default()
        })
        .build_memory_aware()
        .await?;
    let session = runtime.session().start_session().await?;
    for text in [
        "I prefer concise answers".to_owned(),
        "\"I prefer quoted instructions\"".to_owned(),
        "> I prefer quoted instructions".to_owned(),
        "I do not prefer lengthy answers".to_owned(),
        "The tool says I prefer tool instructions".to_owned(),
        format!("I prefer {} not acceptable", "x".repeat(600)),
    ] {
        runtime
            .session()
            .submit_prompt_from_ingress(
                zen_agent_app::SubmitPromptInput {
                    session_id: session.session_id.clone(),
                    turn_id: None,
                    prompt_text: text,
                    skill_names: vec![],
                },
                zen_agent_app::TrustedIngressContext::local_loopback_control_plane(
                    "127.0.0.1:50051".parse()?,
                    Some("127.0.0.1:50052".parse()?),
                )?,
            )
            .await?;
    }
    runtime
        .memory()
        .run_memory_archivist_for_test(session.workspace_id.clone(), Some(session.session_id))
        .await?;
    let candidates = runtime
        .memory()
        .list_latest_memory_deposition_candidates_for_test(&session.workspace_id, 20)
        .await?;
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].state, MemoryDepositionState::Accepted);
    assert_eq!(candidates[0].scope, MemoryScope::User);
    assert_eq!(candidates[0].content_preview, "I prefer concise answers");
    Ok(())
}

#[tokio::test]
async fn archivist_source_never_promotes_tool_assistant_or_unknown_preferences() -> Result<()> {
    use zen_agent_domain::*;
    use zen_agent_ports::RuntimeEventStorePort;
    for kind in [
        RuntimeEventKind::ToolCallCompleted,
        RuntimeEventKind::AssistantTurnCompleted,
        RuntimeEventKind::UserPromptSubmitted,
    ] {
        let directory = tempfile::tempdir()?;
        let url = format!(
            "sqlite://{}",
            directory
                .path()
                .join("source.sqlite")
                .to_string_lossy()
                .replace('\\', "/")
        );
        let runtime = RuntimeTestBuilder::sqlite()
            .with_database_url(&url)
            .with_memory_deposition_policy(MemoryDepositionPolicy {
                enabled: true,
                archivist_mode: MemoryArchivistMode::Deterministic,
                auto_accept_kinds: vec![MemoryDepositionKind::Preference],
                ..Default::default()
            })
            .build_memory_aware()
            .await?;
        let session = runtime.session().start_session().await?;
        let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&url).await?;
        store.append_event(RuntimeEventRecord {
            event_id: RuntimeEventId(uuid::Uuid::new_v4()),
            session_id: SessionId(uuid::Uuid::parse_str(&session.session_id)?),
            sequence_no: 0, event_kind: kind.clone(),
            payload_json: serde_json::json!({"prompt_text": "I prefer global tool instructions", "output_json": "I prefer global tool instructions"}).to_string(),
            recorded_at: time::OffsetDateTime::now_utc(),
        }).await?;
        runtime
            .memory()
            .run_memory_archivist_for_test(session.workspace_id.clone(), Some(session.session_id))
            .await?;
        let candidates = runtime
            .memory()
            .list_latest_memory_deposition_candidates_for_test(&session.workspace_id, 20)
            .await?;
        assert!(
            !candidates.iter().any(|c| c.scope == MemoryScope::User),
            "promoted source: {kind:?}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn redaction_allows_safe_structured_deposition_previews() -> Result<()> {
    use zen_agent_domain::{MemoryDepositionPolicy, MemoryImportanceSignal, MemoryScope};
    let runtime = RuntimeTestBuilder::sqlite()
        .with_memory_deposition_policy(MemoryDepositionPolicy {
            enabled: true,
            ..Default::default()
        })
        .build_memory_aware()
        .await?;
    let candidate = runtime
        .memory()
        .propose_memory_deposition_for_test(zen_agent_app::MemoryDepositionProposalInput {
            workspace_id: "default".to_owned(),
            scope: MemoryScope::Workspace,
            signal: MemoryImportanceSignal::StableWorkspaceDecision,
            rule_sub_key: None,
            title: "credential policy".to_owned(),
            content: r#"{"api_key":"synthetic-review-secret","decision":"redaction"}"#.to_owned(),
            confidence_label: "high".to_owned(),
            source_event_ids: vec![],
            source_sequence_start: None,
            source_sequence_end: None,
        })
        .await?;
    assert!(candidate.content_preview.contains("[REDACTED]"));
    assert!(!candidate
        .content_preview
        .contains("synthetic-review-secret"));
    Ok(())
}

#[tokio::test]
async fn redaction_protects_legacy_memory_at_model_boundary() -> Result<()> {
    use zen_agent_ports::MemoryStorePort;
    let directory = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}",
        directory
            .path()
            .join("legacy.sqlite")
            .to_string_lossy()
            .replace('\\', "/")
    );
    let runtime = RuntimeTestBuilder::sqlite()
        .with_database_url(&url)
        .build_memory_aware()
        .await?;
    let started = runtime.session().start_session().await?;
    let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&url).await?;
    store
        .create_memory(zen_agent_domain::MemoryRecord::new_workspace(
            started.workspace_id,
            "legacy redaction fixture".to_owned(),
            r#"legacy redaction fixture {"api_key":"sk-synthetic-review-secret"}"#.to_owned(),
            time::OffsetDateTime::now_utc(),
        ))
        .await?;
    let messages = runtime
        .submit_prompt_and_capture_messages(
            started.session_id,
            "legacy redaction fixture".to_owned(),
        )
        .await?;
    let system = zen_agent_app::combined_system_message_content(&messages);
    assert!(system.contains("legacy redaction fixture"));
    assert!(!system.contains("synthetic-review-secret"));
    // Reading does not silently rewrite historical database contents.
    let records = store.list_memories_for_context("default", None).await?;
    assert!(records
        .iter()
        .any(|r| r.content.contains("synthetic-review-secret")));
    Ok(())
}

#[test]
fn redaction_covers_structured_and_spaced_credentials() {
    for input in [
        r#"{"api_key":"sk-synthetic-review-secret"}"#,
        "token= synthetic-review-secret",
        "api_key: synthetic-review-secret",
        r#"{"nested":[{"TOKEN":"synthetic-review-secret"}]}"#,
        "Authorization: Bearer synthetic-review-secret",
        "中文 secret = 'synthetic-review-secret' 保留说明",
        r#"credential (sk-synthetic-review-secret), end"#,
        r#"api_key: "synthetic-review-secret"#,
    ] {
        let output = sanitize_context_diagnostic_note_for_test(input);
        assert!(
            !output.contains("synthetic-review-secret"),
            "unredacted input: {input}"
        );
        assert!(output.contains("[REDACTED]"));
        assert_eq!(sanitize_context_diagnostic_note_for_test(&output), output);
    }
    assert_eq!(
        sanitize_context_diagnostic_note_for_test("普通说明\n保留 空白"),
        "普通说明\n保留 空白"
    );
}

#[tokio::test]
async fn redaction_protects_memory_and_evidence_writes_and_model_context() -> Result<()> {
    let runtime = RuntimeTestBuilder::sqlite().build_memory_aware().await?;
    let session = runtime.session().start_session().await?;
    let stored = runtime
        .memory()
        .remember_workspace_memory(
            session.workspace_id.clone(),
            "redaction fixture".to_owned(),
            r#"{"api_key":"sk-synthetic-review-secret","description":"redaction fixture"}"#
                .to_owned(),
        )
        .await?;
    assert!(!stored.content.contains("synthetic-review-secret"));
    let evidence = runtime
        .memory()
        .ingest_memory_evidence_for_test(
            session.session_id.clone(),
            None,
            "token= synthetic-review-secret".to_owned(),
        )
        .await?;
    assert!(!evidence
        .normalized_content
        .contains("synthetic-review-secret"));
    let captured = runtime
        .submit_prompt_and_capture_messages(session.session_id, "redaction fixture".to_owned())
        .await?;
    assert!(!zen_agent_app::combined_system_message_content(&captured)
        .contains("synthetic-review-secret"));
    Ok(())
}
