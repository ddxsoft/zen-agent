use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_app::{
    load_model_loop_events_from_store_for_test, load_or_rebuild_session_prompt_context,
    reduce_tool_loop_recheck_messages_for_test, FullHistorySpyMode,
    ProjectionReadSpyRuntimeEventStore,
};
use zen_agent_core::ContextCompressionPolicy;
use zen_agent_domain::{
    AssistantTurnCompletedPayload, CompactionCheckpointRecord, ContextReductionPolicy,
    ModelMessage, ModelToolCall, ReplayInvocationLoadContext, ReplayLoadBudget, ReplayLoadSnapshot,
    ReplayLoadTarget, RuntimeEventId, RuntimeEventKind, RuntimeEventRecord,
    SessionContextProjectionId, SessionContextProjectionRecord, SessionId, SessionLifecycleState,
    SessionRecord, ToolOutputContextProjectionRecord, UserPromptSubmittedPayload,
};
use zen_agent_ports::{ContextProjectionStorePort, RuntimeEventStorePort, SessionStorePort};

struct EmptyProjectionStore;

struct ReadFailingProjectionStore;

#[async_trait]
impl ContextProjectionStorePort for EmptyProjectionStore {
    async fn upsert_latest_session_projection(
        &self,
        projection: SessionContextProjectionRecord,
    ) -> Result<SessionContextProjectionRecord> {
        Ok(projection)
    }

    async fn get_latest_session_projection(
        &self,
        _session_id: &SessionId,
    ) -> Result<Option<SessionContextProjectionRecord>> {
        Ok(None)
    }

    async fn insert_tool_output_projection(
        &self,
        projection: ToolOutputContextProjectionRecord,
    ) -> Result<ToolOutputContextProjectionRecord> {
        Ok(projection)
    }

    async fn get_tool_output_projection(
        &self,
        _tool_call_id: &str,
    ) -> Result<Option<ToolOutputContextProjectionRecord>> {
        Ok(None)
    }

    async fn insert_compaction_checkpoint(
        &self,
        checkpoint: CompactionCheckpointRecord,
    ) -> Result<CompactionCheckpointRecord> {
        Ok(checkpoint)
    }

    async fn get_latest_compaction_checkpoint(
        &self,
        _session_id: &SessionId,
    ) -> Result<Option<CompactionCheckpointRecord>> {
        Ok(None)
    }
}

#[async_trait]
impl ContextProjectionStorePort for ReadFailingProjectionStore {
    async fn upsert_latest_session_projection(
        &self,
        projection: SessionContextProjectionRecord,
    ) -> Result<SessionContextProjectionRecord> {
        Ok(projection)
    }

    async fn get_latest_session_projection(
        &self,
        _session_id: &SessionId,
    ) -> Result<Option<SessionContextProjectionRecord>> {
        anyhow::bail!("projection read fault injected")
    }

    async fn insert_tool_output_projection(
        &self,
        projection: ToolOutputContextProjectionRecord,
    ) -> Result<ToolOutputContextProjectionRecord> {
        Ok(projection)
    }

    async fn get_tool_output_projection(
        &self,
        _tool_call_id: &str,
    ) -> Result<Option<ToolOutputContextProjectionRecord>> {
        Ok(None)
    }

    async fn insert_compaction_checkpoint(
        &self,
        checkpoint: CompactionCheckpointRecord,
    ) -> Result<CompactionCheckpointRecord> {
        Ok(checkpoint)
    }

    async fn get_latest_compaction_checkpoint(
        &self,
        _session_id: &SessionId,
    ) -> Result<Option<CompactionCheckpointRecord>> {
        Ok(None)
    }
}

async fn fixture(event_count: usize) -> Result<(SqliteRuntimeStateStore, SessionRecord)> {
    let db_url = temp_sqlite_database_url("v0191-m1-characterization");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let now = OffsetDateTime::now_utc();
    let session = SessionRecord {
        owner_id: zen_agent_domain::UserId::local_single_user(),
        project_id: None,
        repository_binding_id: None,
        repository_binding_version: None,
        base_sha: None,
        head_branch: None,
        session_id: SessionId(Uuid::new_v4()),
        workspace_id: "workspace-1".to_owned(),
        authorization_root: std::env::temp_dir(),
        working_directory: std::env::temp_dir(),
        lifecycle_state: SessionLifecycleState::Idle,
        created_at: now,
        updated_at: now,
    };
    store.create_session(session.clone()).await?;
    for event_index in 0..event_count {
        let (event_kind, payload_json) = if event_index % 2 == 0 {
            (
                RuntimeEventKind::UserPromptSubmitted,
                serde_json::to_string(&UserPromptSubmittedPayload {
                    turn_id: format!("turn-{event_index}"),
                    prompt_text: format!("prompt-{event_index}"),
                })?,
            )
        } else {
            (
                RuntimeEventKind::AssistantTurnCompleted,
                serde_json::to_string(&AssistantTurnCompletedPayload {
                    task_id: format!("task-{event_index}"),
                    turn_id: format!("turn-{}", event_index - 1),
                    assistant_text: format!("answer-{event_index}"),
                })?,
            )
        };
        store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: session.session_id.clone(),
                sequence_no: 1,
                event_kind,
                payload_json,
                recorded_at: now,
            })
            .await?;
    }
    Ok((store, session))
}

#[tokio::test]
async fn submit_prompt_rebuild_baseline_hits_full_history_product_path() -> Result<()> {
    let (store, session) = fixture(4).await?;
    let spy = ProjectionReadSpyRuntimeEventStore::new(store, FullHistorySpyMode::Blocking);
    let result = load_or_rebuild_session_prompt_context(
        &session.session_id,
        &session.workspace_id,
        &spy,
        &EmptyProjectionStore,
        &ContextCompressionPolicy::for_p4_m2(),
    )
    .await;

    assert!(result.is_err());
    let reads = spy.snapshot();
    assert_eq!(reads.full_history_reads, 1);
    assert_eq!(reads.metadata_page_reads, 0);
    assert_eq!(reads.materialization_reads, 0);
    Ok(())
}

#[tokio::test]
async fn model_loop_full_history_read_scale_grows_with_session_history() -> Result<()> {
    for event_count in [2, 20] {
        let (store, session) = fixture(event_count).await?;
        let spy = ProjectionReadSpyRuntimeEventStore::new(store, FullHistorySpyMode::Observing);
        let events = load_model_loop_events_from_store_for_test(&spy, &session).await?;
        let reads = spy.snapshot();

        assert_eq!(events.len(), event_count);
        assert_eq!(reads.full_history_reads, 1);
        assert_eq!(reads.full_history_events_returned, event_count);
        assert_eq!(reads.metadata_page_reads, 0);
    }
    Ok(())
}

#[tokio::test]
async fn persisted_projection_baseline_reads_only_after_frontier() -> Result<()> {
    let (store, session) = fixture(6).await?;
    let now = OffsetDateTime::now_utc();
    store
        .upsert_latest_session_projection(SessionContextProjectionRecord {
            projection_id: SessionContextProjectionId(Uuid::new_v4()),
            session_id: session.session_id.clone(),
            workspace_id: session.workspace_id.clone(),
            through_sequence_no: 2,
            source_first_sequence_no: 1,
            source_last_sequence_no: 2,
            source_event_count: 2,
            compression_reason: "m1_characterization".to_owned(),
            compressed_transcript: "persisted baseline".to_owned(),
            created_at: now,
            updated_at: now,
        })
        .await?;
    let spy = ProjectionReadSpyRuntimeEventStore::new(store.clone(), FullHistorySpyMode::Blocking);
    let context = load_or_rebuild_session_prompt_context(
        &session.session_id,
        &session.workspace_id,
        &spy,
        &store,
        &ContextCompressionPolicy::for_p4_m2(),
    )
    .await?;

    assert!(context.used_persisted_projection);
    assert_eq!(context.replay_events.len(), 4);
    let reads = spy.snapshot();
    assert_eq!(reads.full_history_reads, 0);
    assert_eq!(reads.after_frontier_reads, 1);
    assert_eq!(reads.after_frontier_events_returned, 4);
    assert_eq!(reads.summary_reads, 1);
    assert_eq!(reads.metadata_page_reads, 0);
    Ok(())
}

#[tokio::test]
async fn projection_read_failure_degrades_through_the_full_history_path() -> Result<()> {
    let (store, session) = fixture(4).await?;
    let spy = ProjectionReadSpyRuntimeEventStore::new(store, FullHistorySpyMode::Blocking);
    let result = load_or_rebuild_session_prompt_context(
        &session.session_id,
        &session.workspace_id,
        &spy,
        &ReadFailingProjectionStore,
        &ContextCompressionPolicy::for_p4_m2(),
    )
    .await;

    assert!(result.is_err());
    let reads = spy.snapshot();
    assert_eq!(reads.full_history_reads, 1);
    assert_eq!(reads.metadata_page_reads, 0);
    assert_eq!(reads.materialization_reads, 0);
    Ok(())
}

#[tokio::test]
async fn first_rebuild_then_subsequent_load_reuses_persisted_projection() -> Result<()> {
    let (store, session) = fixture(8).await?;
    let first_spy =
        ProjectionReadSpyRuntimeEventStore::new(store.clone(), FullHistorySpyMode::Observing);
    let first = load_or_rebuild_session_prompt_context(
        &session.session_id,
        &session.workspace_id,
        &first_spy,
        &store,
        &ContextCompressionPolicy::for_p4_m2(),
    )
    .await?;
    assert_eq!(first.projection_source, "rebuilt");
    assert!(!first.used_persisted_projection);
    let first_frontier = first.through_sequence_no.expect("rebuilt frontier");
    let first_reads = first_spy.snapshot();
    assert_eq!(first_reads.full_history_reads, 1);
    assert_eq!(first_reads.metadata_page_reads, 0);

    let second_spy =
        ProjectionReadSpyRuntimeEventStore::new(store.clone(), FullHistorySpyMode::Blocking);
    let second = load_or_rebuild_session_prompt_context(
        &session.session_id,
        &session.workspace_id,
        &second_spy,
        &store,
        &ContextCompressionPolicy::for_p4_m2(),
    )
    .await?;
    assert_eq!(second.projection_source, "persisted");
    assert!(second.used_persisted_projection);
    assert_eq!(second.through_sequence_no, Some(first_frontier));
    assert!(second
        .replay_events
        .iter()
        .all(|event| event.sequence_no > first_frontier));
    let second_reads = second_spy.snapshot();
    assert_eq!(second_reads.full_history_reads, 0);
    assert_eq!(second_reads.after_frontier_reads, 1);
    assert_eq!(second_reads.summary_reads, 1);
    assert_eq!(second_reads.metadata_page_reads, 0);
    assert_eq!(second_reads.materialization_reads, 0);
    Ok(())
}

#[tokio::test]
async fn tool_loop_active_chain_and_recovery_dependency_remain_invocation_local() -> Result<()> {
    let (store, session) = fixture(2).await?;
    let spy = ProjectionReadSpyRuntimeEventStore::new(store, FullHistorySpyMode::Observing);
    let durable_events = load_model_loop_events_from_store_for_test(&spy, &session).await?;
    assert_eq!(durable_events.len(), 2);
    assert!(durable_events
        .iter()
        .all(|event| !event.payload_json.contains("tool-active")));

    let assistant_call = ModelMessage::assistant_tool_calls(vec![ModelToolCall {
        tool_call_id: "tool-active".to_owned(),
        tool_name: "native.echo".to_owned(),
        arguments_json: r#"{"value":"pending"}"#.to_owned(),
    }]);
    let tool_result = ModelMessage::tool(
        "tool-active",
        Some("native.echo".to_owned()),
        "active tool result must remain",
    );
    let approval_dependency = ModelMessage::user("approval recovery dependency must remain");
    let messages = vec![
        ModelMessage::system("system"),
        approval_dependency.clone(),
        assistant_call.clone(),
        tool_result.clone(),
    ];
    let outcome = reduce_tool_loop_recheck_messages_for_test(
        messages.clone(),
        ContextReductionPolicy::default(),
        session.session_id.clone(),
        session.workspace_id.clone(),
        durable_events.clone(),
    )
    .await?;
    let without_active = reduce_tool_loop_recheck_messages_for_test(
        vec![ModelMessage::system("system"), approval_dependency.clone()],
        ContextReductionPolicy::default(),
        session.session_id,
        session.workspace_id,
        durable_events,
    )
    .await?;

    let replay_snapshot = ReplayLoadSnapshot::new(
        None,
        ReplayLoadTarget::Through(2),
        ReplayLoadBudget::new(2, 1, 1_024, 256)?,
    )?;
    let replay_context = ReplayInvocationLoadContext::new(replay_snapshot);

    assert_eq!(outcome.messages, messages);
    assert_eq!(outcome.messages[1], approval_dependency);
    assert_eq!(outcome.messages[2], assistant_call);
    assert_eq!(outcome.messages[3], tool_result);
    assert!(outcome.final_estimated_input_units > without_active.final_estimated_input_units);
    assert_eq!(replay_context.ledger().consumed_events(), 0);
    assert_eq!(replay_context.ledger().consumed_payload_bytes(), 0);
    Ok(())
}

#[tokio::test]
#[ignore = "v0.19.1 M4 turns SubmitPrompt replay loading bounded"]
async fn submit_prompt_replay_avoids_full_history_after_frontier() -> Result<()> {
    let (store, session) = fixture(12).await?;
    let spy = ProjectionReadSpyRuntimeEventStore::new(store, FullHistorySpyMode::Blocking);
    let result = load_or_rebuild_session_prompt_context(
        &session.session_id,
        &session.workspace_id,
        &spy,
        &EmptyProjectionStore,
        &ContextCompressionPolicy::for_p4_m2(),
    )
    .await;
    let reads = spy.snapshot();
    assert!(result.is_ok());
    assert_eq!(reads.full_history_reads, 0);
    assert!(reads.metadata_page_reads > 0);
    Ok(())
}

#[tokio::test]
#[ignore = "v0.19.1 M4 turns ToolLoopRecheck replay loading bounded"]
async fn tool_loop_recheck_avoids_full_history_after_frontier() -> Result<()> {
    let (store, session) = fixture(12).await?;
    let spy = ProjectionReadSpyRuntimeEventStore::new(store, FullHistorySpyMode::Blocking);
    let result = load_model_loop_events_from_store_for_test(&spy, &session).await;
    let reads = spy.snapshot();
    assert!(result.is_ok());
    assert_eq!(reads.full_history_reads, 0);
    assert!(reads.metadata_page_reads > 0);
    Ok(())
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}
