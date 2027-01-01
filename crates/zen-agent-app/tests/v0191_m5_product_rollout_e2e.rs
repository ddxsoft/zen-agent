#[path = "support/submit_frontier.rs"]
mod submit_frontier;

use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_app::RuntimeTestBuilder;
use zen_agent_domain::{
    AssistantTurnCompletedPayload, FrontierRuntimeMode, FrontierRuntimePolicyOverride,
    RuntimeEventId, RuntimeEventKind, RuntimeEventRecord, SessionId, UserPromptSubmittedPayload,
};
use zen_agent_ports::{
    ContextProjectionStorePort, RuntimeEventStorePort, SessionProjectionPayloadEncoding,
    WorkspaceFrontierRuntimePolicyEnvelope, WorkspaceFrontierRuntimePolicyOverrideRecord,
    WorkspaceFrontierRuntimePolicyStorePort,
};

struct CountingBoundedPolicyStore {
    reads: Arc<AtomicUsize>,
}

#[async_trait]
impl WorkspaceFrontierRuntimePolicyStorePort for CountingBoundedPolicyStore {
    async fn upsert_workspace_frontier_runtime_policy_override(
        &self,
        _workspace_id: String,
        _override_policy: FrontierRuntimePolicyOverride,
        _rollback_owner_note: String,
        _updated_at: OffsetDateTime,
    ) -> Result<WorkspaceFrontierRuntimePolicyOverrideRecord> {
        anyhow::bail!("counting policy store is read-only")
    }

    async fn get_workspace_frontier_runtime_policy_override(
        &self,
        workspace_id: &str,
    ) -> Result<Option<WorkspaceFrontierRuntimePolicyEnvelope>> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        Ok(Some(WorkspaceFrontierRuntimePolicyEnvelope::Decoded(
            WorkspaceFrontierRuntimePolicyOverrideRecord {
                workspace_id: workspace_id.to_owned(),
                override_policy: FrontierRuntimePolicyOverride {
                    mode: FrontierRuntimeMode::Bounded,
                },
                policy_digest: "sha256:m5-counting-bounded".to_owned(),
                rollback_owner_note: "operator:m5-tool-loop-canary".to_owned(),
                updated_at: fixed_time(1),
            },
        )))
    }

    async fn clear_workspace_frontier_runtime_policy_override(
        &self,
        _workspace_id: &str,
    ) -> Result<()> {
        anyhow::bail!("counting policy store is read-only")
    }
}

#[tokio::test]
async fn submit_shadow_preserves_legacy_messages_and_performs_zero_frontier_writes() -> Result<()> {
    let db_url = temp_database_url("shadow-parity");
    let app = RuntimeTestBuilder::sqlite()
        .with_database_url(db_url.clone())
        .with_frontier_release_default(FrontierRuntimeMode::Legacy)
        .build_memory_aware()
        .await?;
    let started = app.session().start_session().await?;
    seed_long_history(&db_url, &started.session_id, 10).await?;

    // Warm the legacy projection, then compare shadow against the stable legacy
    // read path from the exact same persisted frontier.
    app.submit_prompt_and_capture_messages(started.session_id.clone(), "legacy-warmup".into())
        .await?;
    let legacy = app
        .build_prompt_context_snapshot_for_test(started.session_id.clone(), "current-user")
        .await?;
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session_id = SessionId(Uuid::parse_str(&started.session_id)?);
    let before = store
        .get_latest_session_projection_row_envelope(&session_id)
        .await?;

    app.upsert_workspace_frontier_runtime_policy_override(
        started.workspace_id.clone(),
        FrontierRuntimePolicyOverride {
            mode: FrontierRuntimeMode::Shadow,
        },
        "operator:shadow".to_owned(),
    )
    .await?;
    let shadow = app
        .build_prompt_context_snapshot_for_test(started.session_id, "current-user")
        .await?;
    let after = store
        .get_latest_session_projection_row_envelope(&session_id)
        .await?;

    assert_eq!(shadow.messages, legacy.messages);
    assert_eq!(shadow.prompt_trace.frontier_effective_mode, "shadow");
    assert_eq!(shadow.prompt_trace.frontier_cas_count, 0);
    assert_eq!(after, before, "shadow must not mutate frontier state");
    Ok(())
}

#[tokio::test]
async fn submit_explicit_workspace_bounded_canary_commits_frontier() -> Result<()> {
    let db_url = temp_database_url("bounded-canary");
    let app = RuntimeTestBuilder::sqlite()
        .with_database_url(db_url.clone())
        .with_frontier_release_default(FrontierRuntimeMode::Legacy)
        .build_memory_aware()
        .await?;
    let started = app.session().start_session().await?;
    seed_long_history(&db_url, &started.session_id, 14).await?;
    app.upsert_workspace_frontier_runtime_policy_override(
        started.workspace_id.clone(),
        FrontierRuntimePolicyOverride {
            mode: FrontierRuntimeMode::Bounded,
        },
        "operator:canary".to_owned(),
    )
    .await?;

    let evidence = submit_frontier::submit(&app, &started.session_id, "current-user").await?;
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let envelope = store
        .get_latest_session_projection_row_envelope(&SessionId(Uuid::parse_str(
            &started.session_id,
        )?))
        .await?
        .expect("bounded canary projection");

    assert_eq!(evidence.effective_mode.as_deref(), Some("bounded"));
    assert_eq!(
        evidence.policy_source.as_deref(),
        Some("workspace_override")
    );
    assert_eq!(evidence.selection.as_deref(), Some("committed"));
    assert_eq!(evidence.cas_count, Some(1));
    assert_eq!(
        envelope.payload_encoding,
        SessionProjectionPayloadEncoding::DeterministicFrontierJsonV1
    );
    assert_eq!(
        app.captured_messages_for_test()
            .iter()
            .filter(|message| message.content == "current-user")
            .count(),
        1
    );
    Ok(())
}

#[tokio::test]
async fn bounded_canary_migrates_a_legacy_projection_with_its_exact_source_range() -> Result<()> {
    let db_url = temp_database_url("legacy-migration");
    let app = RuntimeTestBuilder::sqlite()
        .with_database_url(db_url.clone())
        .with_frontier_release_default(FrontierRuntimeMode::Legacy)
        .build_memory_aware()
        .await?;
    let started = app.session().start_session().await?;
    seed_long_history(&db_url, &started.session_id, 10).await?;
    app.submit_prompt_and_capture_messages(started.session_id.clone(), "legacy-warmup".into())
        .await?;
    seed_long_history(&db_url, &started.session_id, 10).await?;
    app.upsert_workspace_frontier_runtime_policy_override(
        started.workspace_id,
        FrontierRuntimePolicyOverride {
            mode: FrontierRuntimeMode::Bounded,
        },
        "operator:migrate".to_owned(),
    )
    .await?;

    let evidence = submit_frontier::submit(&app, &started.session_id, "migration-user").await?;
    let events = app
        .session()
        .list_runtime_events_after(started.session_id.clone(), 0)
        .await?;
    let guard: serde_json::Value = serde_json::from_str(
        &events
            .iter()
            .rev()
            .find(|e| e.event_kind == "ContextFinalGuardEvaluated")
            .unwrap()
            .payload_json,
    )?;
    assert!(guard["context_attempt_metrics_v1"]["source_units"].is_object());
    assert!(guard["context_attempt_metrics_v1"]["constraint_coverage"].is_null());
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let envelope = store
        .get_latest_session_projection_row_envelope(&SessionId(Uuid::parse_str(
            &started.session_id,
        )?))
        .await?
        .expect("migrated deterministic frontier");
    assert_eq!(evidence.selection.as_deref(), Some("committed"));
    assert_eq!(
        envelope.payload_encoding,
        SessionProjectionPayloadEncoding::DeterministicFrontierJsonV1
    );
    assert_eq!(
        envelope.source_event_count,
        usize::try_from(envelope.source_last_sequence_no - envelope.source_first_sequence_no + 1)?
    );
    Ok(())
}

#[tokio::test]
async fn submit_canary_override_is_isolated_by_workspace() -> Result<()> {
    let db_url = temp_database_url("workspace-isolation");
    let app = RuntimeTestBuilder::sqlite()
        .with_database_url(db_url.clone())
        .with_frontier_release_default(FrontierRuntimeMode::Legacy)
        .build_memory_aware()
        .await?;
    let control = app.session().start_session().await?;
    seed_long_history(&db_url, &control.session_id, 14).await?;
    app.upsert_workspace_frontier_runtime_policy_override(
        "unrelated-workspace".to_owned(),
        FrontierRuntimePolicyOverride {
            mode: FrontierRuntimeMode::Bounded,
        },
        "operator:isolated-canary".to_owned(),
    )
    .await?;

    let control_snapshot = app
        .build_prompt_context_snapshot_for_test(control.session_id.clone(), "control-user")
        .await?;
    assert_eq!(
        control_snapshot.prompt_trace.frontier_effective_mode,
        "legacy"
    );
    assert_eq!(control_snapshot.prompt_trace.frontier_cas_count, 0);

    app.upsert_workspace_frontier_runtime_policy_override(
        control.workspace_id,
        FrontierRuntimePolicyOverride {
            mode: FrontierRuntimeMode::Bounded,
        },
        "operator:actual-canary".to_owned(),
    )
    .await?;
    let canary_snapshot = app
        .build_prompt_context_snapshot_for_test(control.session_id, "canary-user")
        .await?;
    assert_eq!(
        canary_snapshot.prompt_trace.frontier_effective_mode,
        "bounded"
    );
    Ok(())
}

#[tokio::test]
async fn submit_kill_switch_forces_legacy_and_zero_new_frontier_writes() -> Result<()> {
    let db_url = temp_database_url("kill-switch");
    let app = RuntimeTestBuilder::sqlite()
        .with_database_url(db_url.clone())
        .with_frontier_kill_switch(true)
        .build_memory_aware()
        .await?;
    let started = app.session().start_session().await?;
    seed_long_history(&db_url, &started.session_id, 14).await?;
    app.upsert_workspace_frontier_runtime_policy_override(
        started.workspace_id,
        FrontierRuntimePolicyOverride {
            mode: FrontierRuntimeMode::Bounded,
        },
        "operator:killed".to_owned(),
    )
    .await?;

    let snapshot = app
        .build_prompt_context_snapshot_for_test(started.session_id, "current-user")
        .await?;
    assert_eq!(snapshot.prompt_trace.frontier_effective_mode, "legacy");
    assert_eq!(snapshot.prompt_trace.frontier_policy_source, "kill_switch");
    assert_eq!(snapshot.prompt_trace.frontier_cas_count, 0);
    assert!(snapshot.prompt_trace.frontier_final_guard_required);
    Ok(())
}

#[tokio::test]
async fn submit_uses_bounded_release_default_after_promotion() -> Result<()> {
    let db_url = temp_database_url("bounded-release-default");
    let app = RuntimeTestBuilder::sqlite()
        .with_database_url(db_url.clone())
        .build_memory_aware()
        .await?;
    let started = app.session().start_session().await?;
    seed_long_history(&db_url, &started.session_id, 14).await?;

    let evidence = submit_frontier::submit(&app, &started.session_id, "default-user").await?;
    assert_eq!(evidence.configured_mode.as_deref(), Some("bounded"));
    assert_eq!(evidence.effective_mode.as_deref(), Some("bounded"));
    assert_eq!(evidence.policy_source.as_deref(), Some("release_default"));
    assert_eq!(evidence.selection.as_deref(), Some("committed"));
    assert_eq!(evidence.final_guard_required, Some(true));
    Ok(())
}

#[tokio::test]
async fn explicit_bounded_canary_is_resolved_for_submit_and_tool_loop_recheck() -> Result<()> {
    let db_url = temp_database_url("bounded-tool-loop-canary");
    let reads = Arc::new(AtomicUsize::new(0));
    let app = RuntimeTestBuilder::sqlite()
        .with_database_url(db_url.clone())
        .with_frontier_release_default(FrontierRuntimeMode::Legacy)
        .with_frontier_runtime_policy_store(Arc::new(CountingBoundedPolicyStore {
            reads: reads.clone(),
        }))
        .build_app()
        .await?;
    let started = app.session().start_session().await?;
    seed_long_history(&db_url, &started.session_id, 14).await?;

    app.session()
        .submit_prompt(
            started.session_id.clone(),
            "please use a tool to echo hello".to_owned(),
        )
        .await?;
    let events = app
        .session()
        .list_runtime_events_after(started.session_id.clone(), 0)
        .await?;
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let projection = store
        .get_latest_session_projection_row_envelope(&SessionId(Uuid::parse_str(
            &started.session_id,
        )?))
        .await?
        .expect("bounded canary projection");

    assert!(reads.load(Ordering::SeqCst) >= 2);
    assert!(events.iter().any(|event| {
        event.event_kind == "ContextSignalEmitted"
            && event
                .payload_json
                .contains("\"reduction_invocation\":\"tool_loop_recheck\"")
    }));
    assert_eq!(
        projection.payload_encoding,
        SessionProjectionPayloadEncoding::DeterministicFrontierJsonV1
    );
    Ok(())
}

#[tokio::test]
async fn kill_switch_covers_tool_loop_without_frontier_writes_or_guard_bypass() -> Result<()> {
    let db_url = temp_database_url("killed-tool-loop");
    let app = RuntimeTestBuilder::sqlite()
        .with_database_url(db_url.clone())
        .with_frontier_release_default(FrontierRuntimeMode::Bounded)
        .with_frontier_kill_switch(true)
        .build_app()
        .await?;
    let started = app.session().start_session().await?;
    seed_long_history(&db_url, &started.session_id, 14).await?;

    app.session()
        .submit_prompt(
            started.session_id.clone(),
            "please use a tool to echo hello".to_owned(),
        )
        .await?;
    let events = app
        .session()
        .list_runtime_events_after(started.session_id.clone(), 0)
        .await?;
    let provider_attempts = events
        .iter()
        .filter(|event| event.event_kind == "ModelCallStarted")
        .count();
    let final_guards = events
        .iter()
        .filter(|event| event.event_kind == "ContextFinalGuardEvaluated")
        .count();
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let projection = store
        .get_latest_session_projection_row_envelope(&SessionId(Uuid::parse_str(
            &started.session_id,
        )?))
        .await?;

    assert!(provider_attempts >= 2);
    assert_eq!(final_guards, provider_attempts);
    assert!(projection.is_none_or(|row| {
        row.payload_encoding == SessionProjectionPayloadEncoding::LegacyTranscriptV0190
    }));
    Ok(())
}

#[tokio::test]
async fn bounded_submit_provider_attempt_has_exactly_one_final_guard() -> Result<()> {
    let db_url = temp_database_url("bounded-final-guard");
    let app = RuntimeTestBuilder::sqlite()
        .with_database_url(db_url.clone())
        .build_memory_aware()
        .await?;
    let started = app.session().start_session().await?;
    seed_long_history(&db_url, &started.session_id, 14).await?;
    app.upsert_workspace_frontier_runtime_policy_override(
        started.workspace_id,
        FrontierRuntimePolicyOverride {
            mode: FrontierRuntimeMode::Bounded,
        },
        "operator:final-guard".to_owned(),
    )
    .await?;

    zen_agent_app::submit_prompt_and_wait_for_terminal(
        &app,
        started.session_id.clone(),
        "provider-current-user",
    )
    .await?;
    let events = app
        .session()
        .list_runtime_events_after(started.session_id, 0)
        .await?;
    let provider_attempts = events
        .iter()
        .filter(|event| event.event_kind == "ModelCallStarted")
        .count();
    let final_guards = events
        .iter()
        .filter(|event| event.event_kind == "ContextFinalGuardEvaluated")
        .count();
    assert!(provider_attempts > 0);
    assert_eq!(final_guards, provider_attempts);
    Ok(())
}

async fn seed_long_history(database_url: &str, session_id: &str, turns: usize) -> Result<()> {
    let store = SqliteRuntimeStateStore::connect(database_url).await?;
    let session_id = SessionId(Uuid::parse_str(session_id)?);
    let mut sequence_no = store
        .summarize_session_events(&session_id)
        .await?
        .last_sequence_no
        .unwrap_or(0)
        + 1;
    for turn in 0..turns {
        let repeated = format!("history-{turn}-{}", "x".repeat(2_000));
        store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: session_id.clone(),
                sequence_no,
                event_kind: RuntimeEventKind::UserPromptSubmitted,
                payload_json: serde_json::to_string(&UserPromptSubmittedPayload {
                    turn_id: format!("turn-{turn}"),
                    prompt_text: repeated,
                })?,
                recorded_at: fixed_time(sequence_no),
            })
            .await?;
        sequence_no += 1;
        store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: session_id.clone(),
                sequence_no,
                event_kind: RuntimeEventKind::AssistantTurnCompleted,
                payload_json: serde_json::to_string(&AssistantTurnCompletedPayload {
                    task_id: format!("task-{turn}"),
                    turn_id: format!("turn-{turn}"),
                    assistant_text: format!("assistant-{turn}-{}", "y".repeat(2_000)),
                })?,
                recorded_at: fixed_time(sequence_no),
            })
            .await?;
        sequence_no += 1;
    }
    Ok(())
}

fn fixed_time(sequence_no: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_800_000_000 + sequence_no).expect("fixed time")
}

fn temp_database_url(name: &str) -> String {
    let path = std::env::temp_dir().join(format!("zen-agent-m5-{name}-{}.sqlite3", Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}

#[tokio::test]
async fn sparse_legacy_transcript_remains_readable_without_promotion() -> Result<()> {
    let url = temp_database_url("sparse");
    let app = RuntimeTestBuilder::sqlite()
        .with_database_url(url.clone())
        .with_frontier_release_default(FrontierRuntimeMode::Bounded)
        .build_memory_aware()
        .await?;
    let started = app.session().start_session().await?;
    let sid = SessionId(Uuid::parse_str(&started.session_id)?);
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    for (seq, kind, payload) in [
        (
            2,
            RuntimeEventKind::UserPromptSubmitted,
            serde_json::json!({"prompt_text":"only edit sparse_file","turn_id":"before"}),
        ),
        (
            3,
            RuntimeEventKind::SessionInterrupted,
            serde_json::json!({}),
        ),
        (
            4,
            RuntimeEventKind::AssistantTurnCompleted,
            serde_json::json!({"turn_id":"before","task_id":"early","assistant_text":"ok"}),
        ),
    ] {
        store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: sid.clone(),
                sequence_no: seq,
                event_kind: kind,
                payload_json: payload.to_string(),
                recorded_at: fixed_time(seq),
            })
            .await?;
    }
    let old=store.upsert_latest_session_projection(zen_agent_domain::SessionContextProjectionRecord::new_for_compression(
        sid.clone(),started.workspace_id,2,4,2,"threshold_exceeded".into(),"COMPRESSED CONTEXT\nEarlier transcript context:\n- user: only edit sparse_file\n- assistant: ok\n".into(),fixed_time(4))).await?;
    seed_long_history(&url, &started.session_id, 14).await?;
    let evidence = submit_frontier::submit(&app, &started.session_id, "current-user").await?;
    assert_eq!(evidence.cas_count, Some(0));
    assert!(app
        .captured_messages_for_test()
        .iter()
        .any(|m| m.content.contains("only edit sparse_file")));
    assert!(store.get_latest_session_projection(&sid).await? == Some(old));
    assert!(store.get_frontier_store_breaker(&sid).await?.is_none());
    Ok(())
}
