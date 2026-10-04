use anyhow::{anyhow, Result};
use async_trait::async_trait;
use std::collections::HashMap;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    AutonomyAuditEvent, AutonomyAuditEventId, AutonomyLevel, DelegationScope, DelegationScopeId,
    FollowUpTask, FollowUpTaskId, GoalMemoryLink, MemoryDepositionCandidate,
    MemoryDepositionRunSummary, MemoryEvidenceChunk, MemoryEvidenceChunkId,
    MemoryEvidenceIngestBatch, MemoryEvidenceIngestReceipt, MemoryEvidenceLifecycleState,
    MemoryEvidenceQuery, MemoryEvidenceReviewState, MemoryEvidenceSourceLink, MemoryId,
    MemoryIdentity, MemoryImportanceRecord, MemoryImportanceReviewState, MemoryRecallAdapterPath,
    MemoryRecallDegradedReason, MemoryRecallDiagnostics, MemoryRecallOutcome, MemoryRecallQuery,
    MemoryRecallReason, MemoryRecallResult, MemoryRecallZeroMatchBucket, MemoryRecord, ProfileFact,
    ProfileFactId, ProfileFactState, RecallChannelBatch, RecallChannelRequest, RuntimeEventId,
    RuntimeEventRecord, ScheduleIntent, ScheduleIntentId, ScheduledAutomationExecutionRecord,
    ScheduledAutomationRun, ScheduledAutomationRunId, SchedulerClaim, SchedulerMutationOutcome,
    SessionId, StewardshipGoal, StewardshipGoalId, WatchTrigger, WatchTriggerId,
};
use zen_agent_ports::{
    AcceptedMemoryImportance, AutonomyStorePort, ClaimedScheduledAutomationRun,
    CommittedMemoryImportance, MemoryDepositionStateCounts, MemoryDepositionStorePort,
    MemoryEvidenceStorePort, MemoryQualityRecallEvent, MemoryStorePort, ProfileFactStorePort,
    RecurringTriggerOccurrenceReservationOutcome, RecurringTriggerOccurrenceReservationRequest,
    RuntimeEventReplayMetadata, RuntimeEventStorePort, ScheduledAutomationClaimRequest,
    ScheduledAutomationCompletionRequest, ScheduledAutomationFailureRequest,
    ScheduledAutomationLeaseRenewRequest, ScheduledAutomationRecoveryRequest,
    ScheduledAutomationRecoverySummary, StewardshipStorePort,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FullHistorySpyMode {
    Blocking,
    Observing,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReplayReadSpySnapshot {
    pub full_history_reads: usize,
    pub full_history_events_returned: usize,
    pub after_frontier_reads: usize,
    pub after_frontier_events_returned: usize,
    pub bounded_history_reads: usize,
    pub metadata_page_reads: usize,
    pub materialization_reads: usize,
    pub summary_reads: usize,
    pub batch_summary_reads: usize,
    pub first_event_reads: usize,
    pub events_by_kind_reads: usize,
}

#[derive(Debug, Default)]
struct ReplayReadSpyCounters {
    full_history_reads: AtomicUsize,
    full_history_events_returned: AtomicUsize,
    after_frontier_reads: AtomicUsize,
    after_frontier_events_returned: AtomicUsize,
    bounded_history_reads: AtomicUsize,
    metadata_page_reads: AtomicUsize,
    materialization_reads: AtomicUsize,
    summary_reads: AtomicUsize,
    batch_summary_reads: AtomicUsize,
    first_event_reads: AtomicUsize,
    events_by_kind_reads: AtomicUsize,
}

#[derive(Debug, Clone)]
pub struct ProjectionReadSpyRuntimeEventStore {
    inner: SqliteRuntimeStateStore,
    mode: FullHistorySpyMode,
    counters: Arc<ReplayReadSpyCounters>,
}

impl ProjectionReadSpyRuntimeEventStore {
    pub fn new(inner: SqliteRuntimeStateStore, mode: FullHistorySpyMode) -> Self {
        Self {
            inner,
            mode,
            counters: Arc::new(ReplayReadSpyCounters::default()),
        }
    }

    pub fn snapshot(&self) -> ReplayReadSpySnapshot {
        ReplayReadSpySnapshot {
            full_history_reads: self.counters.full_history_reads.load(Ordering::SeqCst),
            full_history_events_returned: self
                .counters
                .full_history_events_returned
                .load(Ordering::SeqCst),
            after_frontier_reads: self.counters.after_frontier_reads.load(Ordering::SeqCst),
            after_frontier_events_returned: self
                .counters
                .after_frontier_events_returned
                .load(Ordering::SeqCst),
            bounded_history_reads: self.counters.bounded_history_reads.load(Ordering::SeqCst),
            metadata_page_reads: self.counters.metadata_page_reads.load(Ordering::SeqCst),
            materialization_reads: self.counters.materialization_reads.load(Ordering::SeqCst),
            summary_reads: self.counters.summary_reads.load(Ordering::SeqCst),
            batch_summary_reads: self.counters.batch_summary_reads.load(Ordering::SeqCst),
            first_event_reads: self.counters.first_event_reads.load(Ordering::SeqCst),
            events_by_kind_reads: self.counters.events_by_kind_reads.load(Ordering::SeqCst),
        }
    }
}

#[async_trait]
impl RuntimeEventStorePort for ProjectionReadSpyRuntimeEventStore {
    async fn append_event(&self, event: RuntimeEventRecord) -> Result<RuntimeEventRecord> {
        self.inner.append_event(event).await
    }

    async fn list_session_events(&self, session_id: &SessionId) -> Result<Vec<RuntimeEventRecord>> {
        self.counters
            .full_history_reads
            .fetch_add(1, Ordering::SeqCst);
        if self.mode == FullHistorySpyMode::Blocking {
            return Err(anyhow!(
                "full history replay blocked by projection-read test spy"
            ));
        }
        let events = self.inner.list_session_events(session_id).await?;
        self.counters
            .full_history_events_returned
            .fetch_add(events.len(), Ordering::SeqCst);
        Ok(events)
    }

    async fn summarize_session_events(
        &self,
        session_id: &SessionId,
    ) -> Result<zen_agent_ports::SessionRuntimeEventSummary> {
        self.counters.summary_reads.fetch_add(1, Ordering::SeqCst);
        self.inner.summarize_session_events(session_id).await
    }

    async fn summarize_sessions(
        &self,
        session_ids: &[SessionId],
    ) -> Result<HashMap<SessionId, zen_agent_ports::SessionRuntimeEventSummary>> {
        self.counters
            .batch_summary_reads
            .fetch_add(1, Ordering::SeqCst);
        self.inner.summarize_sessions(session_ids).await
    }

    async fn list_session_events_after(
        &self,
        session_id: &SessionId,
        after_sequence_no: i64,
    ) -> Result<Vec<RuntimeEventRecord>> {
        self.counters
            .after_frontier_reads
            .fetch_add(1, Ordering::SeqCst);
        let events = self
            .inner
            .list_session_events_after(session_id, after_sequence_no)
            .await?;
        self.counters
            .after_frontier_events_returned
            .fetch_add(events.len(), Ordering::SeqCst);
        Ok(events)
    }

    async fn list_session_events_after_bounded(
        &self,
        session_id: &SessionId,
        after_sequence_no: i64,
        limit: usize,
    ) -> Result<Vec<RuntimeEventRecord>> {
        self.counters
            .bounded_history_reads
            .fetch_add(1, Ordering::SeqCst);
        self.inner
            .list_session_events_after_bounded(session_id, after_sequence_no, limit)
            .await
    }

    async fn list_session_events_by_kinds(
        &self,
        session_id: &SessionId,
        event_kinds: &[&str],
    ) -> Result<Vec<RuntimeEventRecord>> {
        self.counters
            .events_by_kind_reads
            .fetch_add(1, Ordering::SeqCst);
        self.inner
            .list_session_events_by_kinds(session_id, event_kinds)
            .await
    }

    async fn first_session_events_by_kind(
        &self,
        session_ids: &[SessionId],
        event_kind: &str,
    ) -> Result<HashMap<SessionId, RuntimeEventRecord>> {
        self.counters
            .first_event_reads
            .fetch_add(1, Ordering::SeqCst);
        self.inner
            .first_session_events_by_kind(session_ids, event_kind)
            .await
    }

    async fn list_session_event_replay_metadata_page(
        &self,
        session_id: &SessionId,
        after_sequence_no: Option<i64>,
        through_sequence_no: i64,
        limit: usize,
    ) -> Result<Vec<RuntimeEventReplayMetadata>> {
        self.counters
            .metadata_page_reads
            .fetch_add(1, Ordering::SeqCst);
        self.inner
            .list_session_event_replay_metadata_page(
                session_id,
                after_sequence_no,
                through_sequence_no,
                limit,
            )
            .await
    }

    async fn materialize_session_events_by_ids(
        &self,
        session_id: &SessionId,
        event_ids: &[RuntimeEventId],
    ) -> Result<Vec<RuntimeEventRecord>> {
        self.counters
            .materialization_reads
            .fetch_add(1, Ordering::SeqCst);
        self.inner
            .materialize_session_events_by_ids(session_id, event_ids)
            .await
    }
}

#[derive(Debug, Clone)]
pub struct FaultInjectingMemoryStore {
    inner: SqliteRuntimeStateStore,
    fail_recall: bool,
    fail_write: bool,
    fail_quality_rollup: bool,
    deposition_run_delay_ms: u64,
    write_attempts: Arc<AtomicUsize>,
}

impl FaultInjectingMemoryStore {
    pub(crate) fn recall_failing(inner: SqliteRuntimeStateStore) -> Self {
        Self {
            inner,
            fail_recall: true,
            fail_write: false,
            fail_quality_rollup: false,
            deposition_run_delay_ms: 0,
            write_attempts: Arc::new(AtomicUsize::new(0)),
        }
    }

    pub(crate) fn write_failing(inner: SqliteRuntimeStateStore) -> Self {
        Self {
            inner,
            fail_recall: false,
            fail_write: true,
            fail_quality_rollup: false,
            deposition_run_delay_ms: 0,
            write_attempts: Arc::new(AtomicUsize::new(0)),
        }
    }

    pub(crate) fn quality_rollup_failing(inner: SqliteRuntimeStateStore) -> Self {
        Self {
            inner,
            fail_recall: false,
            fail_write: false,
            fail_quality_rollup: true,
            deposition_run_delay_ms: 0,
            write_attempts: Arc::new(AtomicUsize::new(0)),
        }
    }

    pub(crate) fn deposition_slow(inner: SqliteRuntimeStateStore, delay_ms: u64) -> Self {
        Self {
            inner,
            fail_recall: false,
            fail_write: false,
            fail_quality_rollup: false,
            deposition_run_delay_ms: delay_ms,
            write_attempts: Arc::new(AtomicUsize::new(0)),
        }
    }
}

#[async_trait]
impl MemoryStorePort for FaultInjectingMemoryStore {
    async fn create_memory(&self, memory: MemoryRecord) -> Result<MemoryRecord> {
        if self.fail_write {
            self.write_attempts.fetch_add(1, Ordering::SeqCst);
            return Err(anyhow!("memory write fault injected"));
        }
        self.inner.create_memory(memory).await
    }

    async fn update_memory(&self, memory: MemoryRecord) -> Result<MemoryRecord> {
        self.inner.update_memory(memory).await
    }

    async fn get_memory(&self, memory_id: &MemoryId) -> Result<Option<MemoryRecord>> {
        self.inner.get_memory(memory_id).await
    }

    async fn load_fts_recall_channel(
        &self,
        _request: RecallChannelRequest,
    ) -> Result<RecallChannelBatch> {
        anyhow::bail!("raw recall channel unsupported by fixture")
    }

    async fn load_keyword_recall_channel(
        &self,
        _request: RecallChannelRequest,
    ) -> Result<RecallChannelBatch> {
        anyhow::bail!("raw recall channel unsupported by fixture")
    }

    async fn resolve_recall_records(
        &self,
        _query: &MemoryRecallQuery,
        _identities: &[MemoryIdentity],
    ) -> Result<Vec<MemoryRecord>> {
        anyhow::bail!("raw recall channel unsupported by fixture")
    }

    async fn recall_memories_for_context(
        &self,
        query: MemoryRecallQuery,
    ) -> Result<Vec<MemoryRecallResult>> {
        query.validate()?;
        if self.fail_recall {
            return Err(anyhow!("memory recall fault injected"));
        }

        let records = self
            .inner
            .list_memories_for_context(&query.workspace_id, query.session_id.as_ref())
            .await?;

        Ok(records
            .into_iter()
            .take(query.limit)
            .map(|record| MemoryRecallResult {
                record,
                score: 0,
                reason: MemoryRecallReason::LegacyFallback,
                matched_terms: Vec::new(),
                degraded_reason: Some(MemoryRecallDegradedReason::ScoreUnavailable),
                score_breakdown: None,
            })
            .collect())
    }

    async fn recall_memories_for_context_with_diagnostics(
        &self,
        query: MemoryRecallQuery,
    ) -> Result<MemoryRecallOutcome> {
        let results = self.recall_memories_for_context(query).await?;
        let count = results.len() as u32;
        Ok(MemoryRecallOutcome {
            diagnostics: MemoryRecallDiagnostics {
                active_channels: Vec::new(),
                execution_status: None,
                adapter_path: MemoryRecallAdapterPath::KeywordFallback,
                candidate_count: count,
                scored_count: count,
                post_min_score_count: count,
                selected_count: 0,
                zero_match_bucket: results
                    .is_empty()
                    .then_some(MemoryRecallZeroMatchBucket::StoreEmpty),
                degraded_reason: Some(MemoryRecallDegradedReason::ScoreUnavailable),
            },
            results,
        })
    }

    async fn list_memories_for_context(
        &self,
        workspace_id: &str,
        session_id: Option<&SessionId>,
    ) -> Result<Vec<MemoryRecord>> {
        self.inner
            .list_memories_for_context(workspace_id, session_id)
            .await
    }

    async fn list_memory_quality_recall_events(
        &self,
        workspace_id: &str,
        since: time::OffsetDateTime,
        until: time::OffsetDateTime,
        limit: u32,
    ) -> Result<Vec<MemoryQualityRecallEvent>> {
        if self.fail_recall || self.fail_quality_rollup {
            return Err(anyhow!("memory quality rollup fault injected"));
        }
        self.inner
            .list_memory_quality_recall_events(workspace_id, since, until, limit)
            .await
    }

    async fn count_committed_memories(&self, workspace_id: &str) -> Result<u32> {
        self.inner.count_committed_memories(workspace_id).await
    }
}

#[async_trait]
impl MemoryEvidenceStorePort for FaultInjectingMemoryStore {
    async fn ingest_memory_evidence(
        &self,
        batch: MemoryEvidenceIngestBatch,
    ) -> Result<MemoryEvidenceIngestReceipt> {
        self.inner.ingest_memory_evidence(batch).await
    }

    async fn get_memory_evidence_chunk(
        &self,
        chunk_id: &MemoryEvidenceChunkId,
    ) -> Result<Option<MemoryEvidenceChunk>> {
        self.inner.get_memory_evidence_chunk(chunk_id).await
    }

    async fn list_memory_evidence(
        &self,
        query: MemoryEvidenceQuery,
    ) -> Result<Vec<MemoryEvidenceChunk>> {
        self.inner.list_memory_evidence(query).await
    }

    async fn list_memory_evidence_source_links(
        &self,
        chunk_id: &MemoryEvidenceChunkId,
    ) -> Result<Vec<MemoryEvidenceSourceLink>> {
        self.inner.list_memory_evidence_source_links(chunk_id).await
    }

    async fn update_memory_evidence_lifecycle(
        &self,
        chunk_id: &MemoryEvidenceChunkId,
        lifecycle: MemoryEvidenceLifecycleState,
        review_state: MemoryEvidenceReviewState,
        reason: Option<String>,
    ) -> Result<Option<MemoryEvidenceChunk>> {
        self.inner
            .update_memory_evidence_lifecycle(chunk_id, lifecycle, review_state, reason)
            .await
    }
}

#[async_trait]
impl MemoryDepositionStorePort for FaultInjectingMemoryStore {
    async fn list_pending_memory_archivist_progress(
        &self,
        limit: u32,
    ) -> Result<Vec<zen_agent_domain::MemoryArchivistProgress>> {
        self.inner
            .list_pending_memory_archivist_progress(limit)
            .await
    }

    async fn get_memory_archivist_progress(
        &self,
        workspace_id: &str,
        session_id: &zen_agent_domain::SessionId,
    ) -> Result<Option<zen_agent_domain::MemoryArchivistProgress>> {
        self.inner
            .get_memory_archivist_progress(workspace_id, session_id)
            .await
    }
    async fn commit_memory_archivist_page(
        &self,
        page: zen_agent_domain::MemoryArchivistPageCommit,
    ) -> Result<zen_agent_domain::MemoryArchivistPageCommitOutcome> {
        if self.deposition_run_delay_ms > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(
                self.deposition_run_delay_ms,
            ))
            .await;
        }
        self.inner.commit_memory_archivist_page(page).await
    }
    async fn admit_memory_deposition(
        &self,
        input: zen_agent_domain::MemoryDepositionAdmission,
    ) -> Result<zen_agent_domain::MemoryDepositionAdmissionReceipt> {
        self.inner.admit_memory_deposition(input).await
    }

    async fn persist_memory_deposition_candidate(
        &self,
        candidate: MemoryDepositionCandidate,
    ) -> Result<MemoryDepositionCandidate> {
        self.inner
            .persist_memory_deposition_candidate(candidate)
            .await
    }

    async fn get_memory_deposition_candidate_by_duplicate_key(
        &self,
        duplicate_key: &str,
    ) -> Result<Option<MemoryDepositionCandidate>> {
        self.inner
            .get_memory_deposition_candidate_by_duplicate_key(duplicate_key)
            .await
    }

    async fn list_latest_memory_deposition_candidates(
        &self,
        workspace_id: &str,
        limit: u32,
    ) -> Result<Vec<MemoryDepositionCandidate>> {
        self.inner
            .list_latest_memory_deposition_candidates(workspace_id, limit)
            .await
    }

    async fn list_accepted_memory_importance(
        &self,
        workspace_id: &str,
        memory_ids: &[MemoryId],
    ) -> Result<Vec<AcceptedMemoryImportance>> {
        self.inner
            .list_accepted_memory_importance(workspace_id, memory_ids)
            .await
    }

    async fn persist_memory_importance_record(
        &self,
        record: MemoryImportanceRecord,
    ) -> Result<MemoryImportanceRecord> {
        self.inner.persist_memory_importance_record(record).await
    }

    async fn review_memory_importance_tag(
        &self,
        workspace_id: &str,
        memory_id: &MemoryId,
        review_state: MemoryImportanceReviewState,
        operator_note: Option<String>,
        now: time::OffsetDateTime,
    ) -> Result<Option<MemoryImportanceRecord>> {
        self.inner
            .review_memory_importance_tag(workspace_id, memory_id, review_state, operator_note, now)
            .await
    }

    async fn list_committed_memory_importance_tags(
        &self,
        workspace_id: &str,
        memory_ids: &[MemoryId],
    ) -> Result<Vec<CommittedMemoryImportance>> {
        self.inner
            .list_committed_memory_importance_tags(workspace_id, memory_ids)
            .await
    }

    async fn list_latest_memory_importance_records(
        &self,
        workspace_id: &str,
        limit: u32,
    ) -> Result<Vec<MemoryImportanceRecord>> {
        self.inner
            .list_latest_memory_importance_records(workspace_id, limit)
            .await
    }

    async fn list_accepted_workspace_tool_rule_memory_ids(
        &self,
        workspace_id: &str,
        limit: usize,
    ) -> Result<Vec<MemoryId>> {
        self.inner
            .list_accepted_workspace_tool_rule_memory_ids(workspace_id, limit)
            .await
    }

    async fn persist_memory_deposition_run(
        &self,
        run: MemoryDepositionRunSummary,
    ) -> Result<MemoryDepositionRunSummary> {
        if self.deposition_run_delay_ms > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(
                self.deposition_run_delay_ms,
            ))
            .await;
        }
        self.inner.persist_memory_deposition_run(run).await
    }

    async fn list_latest_memory_deposition_runs(
        &self,
        workspace_id: &str,
        limit: u32,
    ) -> Result<Vec<MemoryDepositionRunSummary>> {
        self.inner
            .list_latest_memory_deposition_runs(workspace_id, limit)
            .await
    }

    async fn count_committed_memory_importance_tags(&self, workspace_id: &str) -> Result<u32> {
        self.inner
            .count_committed_memory_importance_tags(workspace_id)
            .await
    }

    async fn count_deposition_candidates_by_state(
        &self,
        workspace_id: &str,
        since: time::OffsetDateTime,
        until: time::OffsetDateTime,
    ) -> Result<MemoryDepositionStateCounts> {
        self.inner
            .count_deposition_candidates_by_state(workspace_id, since, until)
            .await
    }
}

#[derive(Debug, Clone)]
pub struct FaultInjectingProfileFactStore {
    inner: SqliteRuntimeStateStore,
}

impl FaultInjectingProfileFactStore {
    pub(crate) fn recall_failing(inner: SqliteRuntimeStateStore) -> Self {
        Self { inner }
    }
}

#[derive(Debug, Clone)]
pub struct FaultInjectingAutonomyStore {
    inner: SqliteRuntimeStateStore,
}

impl FaultInjectingAutonomyStore {
    pub(crate) fn audit_write_failing(inner: SqliteRuntimeStateStore) -> Self {
        Self { inner }
    }
}

#[async_trait]
impl StewardshipStorePort for FaultInjectingAutonomyStore {
    async fn upsert_goal(&self, goal: StewardshipGoal) -> Result<StewardshipGoal> {
        self.inner.upsert_goal(goal).await
    }

    async fn get_goal(&self, goal_id: &StewardshipGoalId) -> Result<Option<StewardshipGoal>> {
        self.inner.get_goal(goal_id).await
    }

    async fn list_goals(&self, state: Option<&str>, limit: usize) -> Result<Vec<StewardshipGoal>> {
        self.inner.list_goals(state, limit).await
    }

    async fn upsert_follow_up(&self, follow_up: FollowUpTask) -> Result<FollowUpTask> {
        self.inner.upsert_follow_up(follow_up).await
    }

    async fn get_follow_up(
        &self,
        follow_up_task_id: &FollowUpTaskId,
    ) -> Result<Option<FollowUpTask>> {
        self.inner.get_follow_up(follow_up_task_id).await
    }

    async fn list_follow_ups_for_goal(
        &self,
        goal_id: &StewardshipGoalId,
        limit: usize,
    ) -> Result<Vec<FollowUpTask>> {
        self.inner.list_follow_ups_for_goal(goal_id, limit).await
    }

    async fn list_ready_follow_ups(&self, limit: usize) -> Result<Vec<FollowUpTask>> {
        self.inner.list_ready_follow_ups(limit).await
    }

    async fn upsert_watch_trigger(&self, trigger: WatchTrigger) -> Result<WatchTrigger> {
        self.inner.upsert_watch_trigger(trigger).await
    }

    async fn get_watch_trigger(
        &self,
        watch_trigger_id: &WatchTriggerId,
    ) -> Result<Option<WatchTrigger>> {
        self.inner.get_watch_trigger(watch_trigger_id).await
    }

    async fn list_active_watch_triggers_due_before(
        &self,
        now: time::OffsetDateTime,
        limit: usize,
    ) -> Result<Vec<WatchTrigger>> {
        self.inner
            .list_active_watch_triggers_due_before(now, limit)
            .await
    }

    async fn list_active_channel_message_watch_triggers(
        &self,
        channel_adapter_id: &str,
        external_thread_id: &str,
        limit: usize,
    ) -> Result<Vec<WatchTrigger>> {
        self.inner
            .list_active_channel_message_watch_triggers(
                channel_adapter_id,
                external_thread_id,
                limit,
            )
            .await
    }

    async fn list_active_task_outcome_watch_triggers(
        &self,
        task_id: &zen_agent_domain::TaskId,
        limit: usize,
    ) -> Result<Vec<WatchTrigger>> {
        self.inner
            .list_active_task_outcome_watch_triggers(task_id, limit)
            .await
    }

    async fn list_watch_triggers_for_goal(
        &self,
        goal_id: &StewardshipGoalId,
        limit: usize,
    ) -> Result<Vec<WatchTrigger>> {
        self.inner
            .list_watch_triggers_for_goal(goal_id, limit)
            .await
    }

    async fn upsert_schedule_intent(&self, intent: ScheduleIntent) -> Result<ScheduleIntent> {
        self.inner.upsert_schedule_intent(intent).await
    }

    async fn get_schedule_intent(
        &self,
        intent_id: &ScheduleIntentId,
    ) -> Result<Option<ScheduleIntent>> {
        self.inner.get_schedule_intent(intent_id).await
    }

    async fn list_schedule_intents(
        &self,
        workspace_id: &str,
        state: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ScheduleIntent>> {
        self.inner
            .list_schedule_intents(workspace_id, state, limit)
            .await
    }

    async fn list_schedule_intents_for_goal(
        &self,
        goal_id: &StewardshipGoalId,
        limit: usize,
    ) -> Result<Vec<ScheduleIntent>> {
        self.inner
            .list_schedule_intents_for_goal(goal_id, limit)
            .await
    }

    async fn reserve_recurring_trigger_occurrence(
        &self,
        request: RecurringTriggerOccurrenceReservationRequest,
    ) -> Result<RecurringTriggerOccurrenceReservationOutcome> {
        self.inner
            .reserve_recurring_trigger_occurrence(request)
            .await
    }

    async fn claim_scheduled_automation_runs(
        &self,
        request: ScheduledAutomationClaimRequest,
    ) -> Result<Vec<ClaimedScheduledAutomationRun>> {
        self.inner.claim_scheduled_automation_runs(request).await
    }

    async fn get_scheduled_automation_execution(
        &self,
        run_id: &ScheduledAutomationRunId,
    ) -> Result<Option<ScheduledAutomationExecutionRecord>> {
        self.inner.get_scheduled_automation_execution(run_id).await
    }

    async fn begin_scheduled_automation_action(
        &self,
        claim: SchedulerClaim,
        now: time::OffsetDateTime,
    ) -> Result<SchedulerMutationOutcome> {
        self.inner
            .begin_scheduled_automation_action(claim, now)
            .await
    }

    async fn renew_scheduled_automation_lease(
        &self,
        request: ScheduledAutomationLeaseRenewRequest,
    ) -> Result<SchedulerMutationOutcome> {
        self.inner.renew_scheduled_automation_lease(request).await
    }

    async fn complete_scheduled_automation_run(
        &self,
        request: ScheduledAutomationCompletionRequest,
    ) -> Result<SchedulerMutationOutcome> {
        self.inner.complete_scheduled_automation_run(request).await
    }

    async fn fail_scheduled_automation_run(
        &self,
        request: ScheduledAutomationFailureRequest,
    ) -> Result<SchedulerMutationOutcome> {
        self.inner.fail_scheduled_automation_run(request).await
    }

    async fn recover_expired_scheduled_automation_runs(
        &self,
        request: ScheduledAutomationRecoveryRequest,
    ) -> Result<ScheduledAutomationRecoverySummary> {
        self.inner
            .recover_expired_scheduled_automation_runs(request)
            .await
    }

    async fn upsert_scheduled_automation_run(
        &self,
        run: ScheduledAutomationRun,
    ) -> Result<ScheduledAutomationRun> {
        self.inner.upsert_scheduled_automation_run(run).await
    }

    async fn get_scheduled_automation_run_by_dedupe_key(
        &self,
        dedupe_key: &str,
    ) -> Result<Option<ScheduledAutomationRun>> {
        self.inner
            .get_scheduled_automation_run_by_dedupe_key(dedupe_key)
            .await
    }

    async fn list_scheduled_automation_runs_for_goal(
        &self,
        goal_id: &StewardshipGoalId,
        limit: usize,
    ) -> Result<Vec<ScheduledAutomationRun>> {
        self.inner
            .list_scheduled_automation_runs_for_goal(goal_id, limit)
            .await
    }

    async fn list_scheduled_automation_candidates(
        &self,
        workspace_id: &str,
        limit: usize,
    ) -> Result<Vec<WatchTrigger>> {
        self.inner
            .list_scheduled_automation_candidates(workspace_id, limit)
            .await
    }

    async fn record_goal_memory_link(&self, link: GoalMemoryLink) -> Result<GoalMemoryLink> {
        self.inner.record_goal_memory_link(link).await
    }

    async fn list_goal_memory_links(
        &self,
        goal_id: &StewardshipGoalId,
        limit: usize,
    ) -> Result<Vec<GoalMemoryLink>> {
        self.inner.list_goal_memory_links(goal_id, limit).await
    }
}

#[async_trait]
impl AutonomyStorePort for FaultInjectingAutonomyStore {
    async fn set_workspace_autonomy_level(
        &self,
        workspace_id: &str,
        level: AutonomyLevel,
    ) -> Result<AutonomyLevel> {
        self.inner
            .set_workspace_autonomy_level(workspace_id, level)
            .await
    }

    async fn get_workspace_autonomy_level(&self, workspace_id: &str) -> Result<AutonomyLevel> {
        self.inner.get_workspace_autonomy_level(workspace_id).await
    }

    async fn upsert_delegation_scope(&self, scope: DelegationScope) -> Result<DelegationScope> {
        self.inner.upsert_delegation_scope(scope).await
    }

    async fn get_delegation_scope(
        &self,
        scope_id: &DelegationScopeId,
    ) -> Result<Option<DelegationScope>> {
        self.inner.get_delegation_scope(scope_id).await
    }

    async fn list_delegation_scopes(
        &self,
        workspace_id: &str,
        state: Option<&str>,
        limit: usize,
    ) -> Result<Vec<DelegationScope>> {
        self.inner
            .list_delegation_scopes(workspace_id, state, limit)
            .await
    }

    async fn list_active_delegations_for_goal(
        &self,
        goal_id: &StewardshipGoalId,
        now: time::OffsetDateTime,
    ) -> Result<Vec<DelegationScope>> {
        self.inner
            .list_active_delegations_for_goal(goal_id, now)
            .await
    }

    async fn record_autonomy_audit_event(
        &self,
        _event: AutonomyAuditEvent,
    ) -> Result<AutonomyAuditEvent> {
        Err(anyhow!("autonomy audit write fault injected"))
    }

    async fn get_autonomy_audit_event(
        &self,
        event_id: &AutonomyAuditEventId,
    ) -> Result<Option<AutonomyAuditEvent>> {
        self.inner.get_autonomy_audit_event(event_id).await
    }

    async fn list_autonomy_audit_events(
        &self,
        workspace_id: &str,
        limit: usize,
    ) -> Result<Vec<AutonomyAuditEvent>> {
        self.inner
            .list_autonomy_audit_events(workspace_id, limit)
            .await
    }
}

#[async_trait]
impl ProfileFactStorePort for FaultInjectingProfileFactStore {
    async fn upsert_profile_fact(&self, fact: ProfileFact) -> Result<ProfileFact> {
        self.inner.upsert_profile_fact(fact).await
    }

    async fn get_profile_fact(
        &self,
        profile_fact_id: &ProfileFactId,
    ) -> Result<Option<ProfileFact>> {
        self.inner.get_profile_fact(profile_fact_id).await
    }

    async fn get_profile_fact_by_key(&self, profile_key: &str) -> Result<Option<ProfileFact>> {
        self.inner.get_profile_fact_by_key(profile_key).await
    }

    async fn list_profile_facts(
        &self,
        state: Option<ProfileFactState>,
        limit: usize,
    ) -> Result<Vec<ProfileFact>> {
        self.inner.list_profile_facts(state, limit).await
    }

    async fn list_active_profile_facts_for_context(
        &self,
        _workspace_id: &str,
        _limit: usize,
    ) -> Result<Vec<ProfileFact>> {
        Err(anyhow!("profile recall fault injected"))
    }

    async fn disable_profile_fact(
        &self,
        profile_fact_id: &ProfileFactId,
        reason: String,
    ) -> Result<Option<ProfileFact>> {
        self.inner
            .disable_profile_fact(profile_fact_id, reason)
            .await
    }

    async fn reset_profile_facts(&self) -> Result<u64> {
        self.inner.reset_profile_facts().await
    }
}
