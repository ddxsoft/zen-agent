use std::collections::HashMap;

use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_domain::{RuntimeEventId, RuntimeEventKind, RuntimeEventRecord, SessionId};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeEventReplayMetadata {
    pub event_id: RuntimeEventId,
    pub sequence_no: i64,
    pub event_kind: RuntimeEventKind,
    pub payload_utf8_bytes: usize,
    pub recorded_at: OffsetDateTime,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionRuntimeEventSummary {
    pub event_count: usize,
    pub last_sequence_no: Option<i64>,
    pub last_event_kind: Option<String>,
    pub last_recorded_at: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LatestSubmittedSkillTurn {
    pub turn_id: String,
    pub prompt_sequence_no: i64,
    pub through_sequence_no: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillTurnEvidenceQuery {
    pub session_id: SessionId,
    pub after_sequence_no: i64,
    pub through_sequence_no: i64,
    pub limit: usize,
}

#[derive(Debug, Clone)]
pub struct SkillTurnEvidencePage {
    pub events: Vec<RuntimeEventRecord>,
    pub has_more: bool,
    pub payload_unavailable: bool,
    pub materialized_bytes: usize,
}

#[async_trait]
pub trait RuntimeEventStorePort: Send + Sync {
    /// Outer None denies access. Inner None means an authorized session without
    /// usable evidence. Check Personal ownership in the same snapshot as the read.
    async fn latest_local_context_attempt(
        &self,
        _session: &SessionId,
        _workspace: &str,
    ) -> Result<Option<Option<zen_agent_domain::ContextAttemptView>>> {
        Ok(None)
    }

    async fn list_session_events_for_owner(
        &self,
        _owner: &zen_agent_domain::UserId,
        _session: &SessionId,
        _after: i64,
        _limit: usize,
    ) -> Result<Vec<RuntimeEventRecord>> {
        anyhow::bail!("team.scope.unavailable")
    }
    async fn list_session_transcript_events_for_owner(
        &self,
        _owner: &zen_agent_domain::UserId,
        _session: &SessionId,
        _limit: usize,
    ) -> Result<Vec<RuntimeEventRecord>> {
        anyhow::bail!("team.scope.unavailable")
    }
    async fn list_session_transcript_events_before_for_owner(
        &self,
        owner: &zen_agent_domain::UserId,
        session: &SessionId,
        before_seq: Option<i64>,
        limit: usize,
    ) -> Result<Vec<RuntimeEventRecord>> {
        let mut events = self
            .list_session_transcript_events_for_owner(owner, session, limit)
            .await?;
        if let Some(seq) = before_seq {
            events.retain(|e| e.sequence_no < seq);
        }
        Ok(events)
    }

    async fn get_latest_submitted_skill_turn(
        &self,
        _session_id: &SessionId,
    ) -> Result<Option<LatestSubmittedSkillTurn>> {
        anyhow::bail!("bounded latest skill turn lookup is unsupported")
    }

    async fn read_skill_turn_evidence(
        &self,
        _query: &SkillTurnEvidenceQuery,
    ) -> Result<SkillTurnEvidencePage> {
        anyhow::bail!("bounded skill turn evidence is unsupported")
    }

    async fn summarize_memory_archivist_window(
        &self,
        _session_id: &SessionId,
        _after: i64,
        _through: i64,
    ) -> Result<zen_agent_domain::MemoryArchivistWindowMetrics> {
        anyhow::bail!("memory archivist window metrics are unsupported")
    }

    async fn list_memory_archivist_events(
        &self,
        _session_id: &SessionId,
        _after: i64,
        _through: i64,
        _limit: usize,
    ) -> Result<Vec<RuntimeEventRecord>> {
        anyhow::bail!("bounded memory archivist events are unsupported")
    }

    async fn list_memory_archivist_verdicts(
        &self,
        _session_id: &SessionId,
        _task_ids: &[String],
        _through: i64,
    ) -> Result<Vec<RuntimeEventRecord>> {
        anyhow::bail!("memory archivist provenance lookup is unsupported")
    }

    async fn append_event(&self, event: RuntimeEventRecord) -> Result<RuntimeEventRecord>;

    async fn list_session_events(&self, session_id: &SessionId) -> Result<Vec<RuntimeEventRecord>>;

    async fn summarize_session_events(
        &self,
        session_id: &SessionId,
    ) -> Result<SessionRuntimeEventSummary>;

    async fn summarize_sessions(
        &self,
        session_ids: &[SessionId],
    ) -> Result<HashMap<SessionId, SessionRuntimeEventSummary>> {
        let mut summaries = HashMap::with_capacity(session_ids.len());
        for session_id in session_ids {
            summaries.insert(
                session_id.clone(),
                self.summarize_session_events(session_id).await?,
            );
        }
        Ok(summaries)
    }

    async fn list_session_events_after(
        &self,
        session_id: &SessionId,
        after_sequence_no: i64,
    ) -> Result<Vec<RuntimeEventRecord>>;

    async fn list_session_events_after_bounded(
        &self,
        session_id: &SessionId,
        after_sequence_no: i64,
        limit: usize,
    ) -> Result<Vec<RuntimeEventRecord>>;

    async fn list_session_events_by_kinds(
        &self,
        session_id: &SessionId,
        event_kinds: &[&str],
    ) -> Result<Vec<RuntimeEventRecord>>;

    async fn first_session_events_by_kind(
        &self,
        session_ids: &[SessionId],
        event_kind: &str,
    ) -> Result<HashMap<SessionId, RuntimeEventRecord>> {
        let mut first_events = HashMap::with_capacity(session_ids.len());
        for session_id in session_ids {
            if let Some(event) = self
                .list_session_events_by_kinds(session_id, &[event_kind])
                .await?
                .into_iter()
                .next()
            {
                first_events.insert(session_id.clone(), event);
            }
        }
        Ok(first_events)
    }

    async fn list_session_event_replay_metadata_page(
        &self,
        _session_id: &SessionId,
        _after_sequence_no: Option<i64>,
        _through_sequence_no: i64,
        _limit: usize,
    ) -> Result<Vec<RuntimeEventReplayMetadata>> {
        anyhow::bail!("replay metadata page unsupported")
    }

    async fn materialize_session_events_by_ids(
        &self,
        _session_id: &SessionId,
        _event_ids: &[RuntimeEventId],
    ) -> Result<Vec<RuntimeEventRecord>> {
        anyhow::bail!("replay materialization unsupported")
    }
}
