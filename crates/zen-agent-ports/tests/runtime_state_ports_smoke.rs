use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    CompactionCheckpointRecord, SessionContextProjectionRecord, ToolOutputContextProjectionRecord,
};
use zen_agent_domain::{
    RuntimeEventId, RuntimeEventKind, RuntimeEventRecord, SessionId, SessionLifecycleState,
    SessionRecord,
};
use zen_agent_ports::{
    ContextProjectionStorePort, RuntimeEventStorePort, SessionListQuery, SessionStorePort,
};

struct NoopStore;

struct NoopProjectionStore;

#[async_trait]
impl ContextProjectionStorePort for NoopProjectionStore {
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
impl SessionStorePort for NoopStore {
    async fn session_authority_restriction(
        &self,
        _session_id: &SessionId,
    ) -> Result<zen_agent_domain::SessionAuthorityRestriction> {
        anyhow::bail!("authority not implemented by NoopStore")
    }

    async fn restrict_session_ingress(
        &self,
        _session_id: &SessionId,
        _origin: Option<zen_agent_domain::ExecutionOrigin>,
    ) -> Result<zen_agent_domain::SessionAuthorityRestriction> {
        anyhow::bail!("authority not implemented by NoopStore")
    }

    async fn create_session(&self, session: SessionRecord) -> Result<SessionRecord> {
        Ok(session)
    }

    async fn get_session(&self, session_id: &SessionId) -> Result<Option<SessionRecord>> {
        Ok(Some(SessionRecord {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: session_id.clone(),
            workspace_id: "default".to_owned(),
            authorization_root: std::env::temp_dir(),
            working_directory: std::env::temp_dir(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: OffsetDateTime::UNIX_EPOCH,
            updated_at: OffsetDateTime::UNIX_EPOCH,
        }))
    }

    async fn update_session(&self, session: SessionRecord) -> Result<SessionRecord> {
        Ok(session)
    }

    async fn list_sessions(&self, query: SessionListQuery) -> Result<Vec<SessionRecord>> {
        let session = self
            .get_session(&SessionId(Uuid::nil()))
            .await?
            .expect("noop session exists");
        Ok(vec![session]
            .into_iter()
            .take(query.bounded_limit())
            .collect())
    }
}

#[async_trait]
impl RuntimeEventStorePort for NoopStore {
    async fn append_event(&self, event: RuntimeEventRecord) -> Result<RuntimeEventRecord> {
        Ok(event)
    }

    async fn list_session_events(&self, session_id: &SessionId) -> Result<Vec<RuntimeEventRecord>> {
        Ok(vec![RuntimeEventRecord {
            event_id: RuntimeEventId(Uuid::nil()),
            session_id: session_id.clone(),
            sequence_no: 1,
            event_kind: RuntimeEventKind::SessionStarted,
            payload_json: "{}".to_owned(),
            recorded_at: OffsetDateTime::UNIX_EPOCH,
        }])
    }

    async fn summarize_session_events(
        &self,
        session_id: &SessionId,
    ) -> Result<zen_agent_ports::SessionRuntimeEventSummary> {
        let events = self.list_session_events(session_id).await?;
        Ok(zen_agent_ports::SessionRuntimeEventSummary {
            event_count: events.len(),
            last_sequence_no: events.last().map(|event| event.sequence_no),
            last_event_kind: events
                .last()
                .map(|event| event.event_kind.as_str().to_owned()),
            last_recorded_at: events.last().map(|event| event.recorded_at),
        })
    }

    async fn list_session_events_after(
        &self,
        session_id: &SessionId,
        after_sequence_no: i64,
    ) -> Result<Vec<RuntimeEventRecord>> {
        let mut events = self.list_session_events(session_id).await?;
        events.push(RuntimeEventRecord {
            event_id: RuntimeEventId(Uuid::from_u128(1)),
            session_id: session_id.clone(),
            sequence_no: 2,
            event_kind: RuntimeEventKind::UserPromptSubmitted,
            payload_json: r#"{"prompt_text":"hello world"}"#.to_owned(),
            recorded_at: OffsetDateTime::UNIX_EPOCH,
        });
        Ok(events
            .into_iter()
            .filter(|event| event.sequence_no > after_sequence_no)
            .collect())
    }

    async fn list_session_events_after_bounded(
        &self,
        session_id: &SessionId,
        after_sequence_no: i64,
        limit: usize,
    ) -> Result<Vec<RuntimeEventRecord>> {
        let mut events = self
            .list_session_events_after(session_id, after_sequence_no)
            .await?;
        events.truncate(limit);
        Ok(events)
    }

    async fn list_session_events_by_kinds(
        &self,
        session_id: &SessionId,
        event_kinds: &[&str],
    ) -> Result<Vec<RuntimeEventRecord>> {
        Ok(self
            .list_session_events(session_id)
            .await?
            .into_iter()
            .filter(|event| {
                event_kinds
                    .iter()
                    .any(|kind| *kind == event.event_kind.as_str())
            })
            .collect())
    }
}

#[tokio::test]
async fn runtime_state_ports_smoke() -> Result<()> {
    let store = NoopStore;
    let session_id = SessionId(Uuid::nil());

    let session = store
        .get_session(&session_id)
        .await?
        .expect("session snapshot should exist");
    let events = store.list_session_events(&session_id).await?;
    let unseen = store.list_session_events_after(&session_id, 1).await?;
    let summaries = store
        .summarize_sessions(std::slice::from_ref(&session_id))
        .await?;
    let first_prompts = store
        .first_session_events_by_kind(
            std::slice::from_ref(&session_id),
            RuntimeEventKind::UserPromptSubmitted.as_str(),
        )
        .await?;
    let updated = store
        .update_session(SessionRecord {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: session_id.clone(),
            workspace_id: "default".to_owned(),
            authorization_root: std::env::temp_dir(),
            working_directory: std::env::temp_dir(),
            lifecycle_state: SessionLifecycleState::Interrupted,
            created_at: OffsetDateTime::UNIX_EPOCH,
            updated_at: OffsetDateTime::UNIX_EPOCH,
        })
        .await?;

    assert_eq!(session.lifecycle_state, SessionLifecycleState::Idle);
    assert_eq!(updated.lifecycle_state, SessionLifecycleState::Interrupted);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event_kind, RuntimeEventKind::SessionStarted);
    assert_eq!(unseen.len(), 1);
    assert_eq!(unseen[0].sequence_no, 2);
    assert_eq!(unseen[0].event_kind, RuntimeEventKind::UserPromptSubmitted);
    assert_eq!(summaries[&session_id].event_count, 1);
    assert!(!first_prompts.contains_key(&session_id));
    Ok(())
}

#[tokio::test]
async fn replay_two_phase_defaults_fail_closed() -> Result<()> {
    let store = NoopStore;
    let session_id = SessionId(Uuid::new_v4());

    let metadata_error = store
        .list_session_event_replay_metadata_page(&session_id, None, 4, 2)
        .await
        .expect_err("metadata default must fail closed");
    assert!(metadata_error
        .to_string()
        .contains("replay metadata page unsupported"));

    let materialization_error = store
        .materialize_session_events_by_ids(&session_id, &[])
        .await
        .expect_err("materialization default must fail closed");
    assert!(materialization_error
        .to_string()
        .contains("replay materialization unsupported"));
    Ok(())
}

#[tokio::test]
async fn projection_row_envelope_default_fails_closed() -> Result<()> {
    let error = NoopProjectionStore
        .get_latest_session_projection_row_envelope(&SessionId(Uuid::new_v4()))
        .await
        .expect_err("projection envelope default must fail closed");
    assert!(error
        .to_string()
        .contains("projection row envelope unsupported"));
    Ok(())
}
