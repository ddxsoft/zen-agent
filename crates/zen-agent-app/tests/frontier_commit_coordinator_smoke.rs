use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    },
};

use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_app::{
    commit_frontier_with_recompute_for_test, FrontierCommitAttempt,
    FrontierCommitCoordinatorDecision, FrontierCommitCoordinatorInput,
    FrontierConflictRecomputeStep,
};
use zen_agent_domain::{
    CompactionCheckpointEvidence, CompactionCheckpointId, CompactionCheckpointRecord,
    CompressionLayer, FrontierStoreAttemptId, FrontierStoreBreakerPolicy,
    FrontierStoreBreakerRecord, FrontierStoreBreakerState, FrontierStoreFailureEvidence,
    FrontierStoreFailureKind, LlmCompactionAttemptRecord, LlmCompactionBreakerRecord,
    ReplayInvocationLoadContext, ReplayLoadBudget, ReplayLoadSnapshot, ReplayLoadTarget,
    SessionContextProjectionId, SessionContextProjectionRecord, SessionId,
    ToolOutputContextProjectionRecord,
};
use zen_agent_ports::{
    ContextProjectionStorePort, ExpectedFrontier, FrontierCommitCommand, FrontierCommitOutcome,
    FrontierCommitRejectionReason, SessionProjectionRowToken,
};

enum ScriptedCommit {
    Conflict(SessionProjectionRowToken),
    Advanced,
    Rejected,
    Error,
}

struct ScriptedFrontierStore {
    commits: Mutex<VecDeque<ScriptedCommit>>,
    attempts: AtomicUsize,
    breaker_read_fails: bool,
    breaker: Option<FrontierStoreBreakerRecord>,
    failure_inserts: AtomicUsize,
}

impl ScriptedFrontierStore {
    fn new(commits: impl IntoIterator<Item = ScriptedCommit>) -> Self {
        Self {
            commits: Mutex::new(commits.into_iter().collect()),
            attempts: AtomicUsize::new(0),
            breaker_read_fails: false,
            breaker: None,
            failure_inserts: AtomicUsize::new(0),
        }
    }
    fn read_failure() -> Self {
        Self {
            commits: Mutex::new(VecDeque::new()),
            attempts: AtomicUsize::new(0),
            breaker_read_fails: true,
            breaker: None,
            failure_inserts: AtomicUsize::new(0),
        }
    }

    fn with_breaker(breaker: FrontierStoreBreakerRecord) -> Self {
        Self {
            commits: Mutex::new(VecDeque::new()),
            attempts: AtomicUsize::new(0),
            breaker_read_fails: false,
            breaker: Some(breaker),
            failure_inserts: AtomicUsize::new(0),
        }
    }
}

#[async_trait]
impl ContextProjectionStorePort for ScriptedFrontierStore {
    async fn compare_and_advance_session_frontier(
        &self,
        command: FrontierCommitCommand,
    ) -> Result<FrontierCommitOutcome> {
        self.attempts.fetch_add(1, Ordering::SeqCst);
        match self
            .commits
            .lock()
            .expect("scripts")
            .pop_front()
            .expect("commit script")
        {
            ScriptedCommit::Conflict(current) => Ok(FrontierCommitOutcome::Conflict {
                current: Some(current),
            }),
            ScriptedCommit::Advanced => Ok(FrontierCommitOutcome::Advanced {
                projection_id: command.candidate_projection.projection_id,
                through_sequence_no: command.candidate_projection.through_sequence_no,
                checkpoint_id: command.candidate_checkpoint.evidence.checkpoint_id,
            }),
            ScriptedCommit::Rejected => Ok(FrontierCommitOutcome::Rejected {
                reason: FrontierCommitRejectionReason::CoverageMismatch,
            }),
            ScriptedCommit::Error => anyhow::bail!("scripted store failure"),
        }
    }
    async fn get_frontier_store_breaker(
        &self,
        _session_id: &SessionId,
    ) -> Result<Option<FrontierStoreBreakerRecord>> {
        if self.breaker_read_fails {
            anyhow::bail!("scripted breaker read failure")
        } else {
            Ok(self.breaker.clone())
        }
    }
    async fn upsert_frontier_store_breaker(
        &self,
        record: FrontierStoreBreakerRecord,
    ) -> Result<FrontierStoreBreakerRecord> {
        Ok(record)
    }
    async fn insert_frontier_store_failure(
        &self,
        evidence: FrontierStoreFailureEvidence,
    ) -> Result<FrontierStoreFailureEvidence> {
        self.failure_inserts.fetch_add(1, Ordering::SeqCst);
        Ok(evidence)
    }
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
    async fn upsert_llm_compaction_breaker(
        &self,
        breaker: LlmCompactionBreakerRecord,
    ) -> Result<LlmCompactionBreakerRecord> {
        Ok(breaker)
    }
    async fn insert_llm_compaction_attempt(
        &self,
        attempt: LlmCompactionAttemptRecord,
    ) -> Result<LlmCompactionAttemptRecord> {
        Ok(attempt)
    }
}

struct ChargingRecomputeStep {
    attempts: VecDeque<Option<FrontierCommitAttempt>>,
    calls: usize,
}

struct FailingReloadStep;

#[async_trait]
impl FrontierConflictRecomputeStep for FailingReloadStep {
    async fn reload_and_recompute(
        &mut self,
        _current: Option<SessionProjectionRowToken>,
        _load_context: &mut ReplayInvocationLoadContext,
        _recompute_ordinal: u8,
    ) -> Result<Option<FrontierCommitAttempt>> {
        anyhow::bail!("scripted reload failure")
    }
}

#[async_trait]
impl FrontierConflictRecomputeStep for ChargingRecomputeStep {
    async fn reload_and_recompute(
        &mut self,
        _current: Option<SessionProjectionRowToken>,
        load_context: &mut ReplayInvocationLoadContext,
        _recompute_ordinal: u8,
    ) -> Result<Option<FrontierCommitAttempt>> {
        self.calls += 1;
        load_context.charge_metadata_page()?;
        Ok(self.attempts.pop_front().expect("recompute script"))
    }
}

#[tokio::test]
async fn two_conflicts_recompute_twice_with_one_ledger_then_third_attempt_advances() -> Result<()> {
    let store = ScriptedFrontierStore::new([
        ScriptedCommit::Conflict(token(4)),
        ScriptedCommit::Conflict(token(8)),
        ScriptedCommit::Advanced,
    ]);
    let mut load_context = replay_context()?;
    let mut recompute = ChargingRecomputeStep {
        attempts: VecDeque::from([Some(attempt(4, 8, 2)), Some(attempt(8, 12, 3))]),
        calls: 0,
    };
    let policy = FrontierStoreBreakerPolicy::default();
    let decision = commit_frontier_with_recompute_for_test(FrontierCommitCoordinatorInput {
        store: &store,
        load_context: &mut load_context,
        recompute_step: &mut recompute,
        breaker_policy: &policy,
        breaker_enabled: true,
        initial_attempt: attempt(0, 4, 1),
    })
    .await?;
    assert!(matches!(
        decision,
        FrontierCommitCoordinatorDecision::Advanced { .. }
    ));
    assert_eq!(store.attempts.load(Ordering::SeqCst), 3);
    assert_eq!(recompute.calls, 2);
    assert_eq!(load_context.ledger().consumed_pages(), 2);
    Ok(())
}

#[tokio::test]
async fn third_conflict_exhausts_without_fourth_cas() -> Result<()> {
    let store = ScriptedFrontierStore::new([
        ScriptedCommit::Conflict(token(4)),
        ScriptedCommit::Conflict(token(8)),
        ScriptedCommit::Conflict(token(12)),
    ]);
    let mut load_context = replay_context()?;
    let mut recompute = ChargingRecomputeStep {
        attempts: VecDeque::from([Some(attempt(4, 8, 2)), Some(attempt(8, 12, 3))]),
        calls: 0,
    };
    let policy = FrontierStoreBreakerPolicy::default();
    let decision = commit_frontier_with_recompute_for_test(FrontierCommitCoordinatorInput {
        store: &store,
        load_context: &mut load_context,
        recompute_step: &mut recompute,
        breaker_policy: &policy,
        breaker_enabled: true,
        initial_attempt: attempt(0, 4, 1),
    })
    .await?;
    assert!(matches!(
        decision,
        FrontierCommitCoordinatorDecision::ConflictExhausted { .. }
    ));
    assert_eq!(store.attempts.load(Ordering::SeqCst), 3);
    assert_eq!(recompute.calls, 2);
    Ok(())
}

#[tokio::test]
async fn breaker_read_degradation_and_commit_error_never_blind_retry() -> Result<()> {
    let policy = FrontierStoreBreakerPolicy::default();
    let mut load_context = replay_context()?;
    let mut recompute = ChargingRecomputeStep {
        attempts: VecDeque::new(),
        calls: 0,
    };
    let read_failure = ScriptedFrontierStore::read_failure();
    let decision = commit_frontier_with_recompute_for_test(FrontierCommitCoordinatorInput {
        store: &read_failure,
        load_context: &mut load_context,
        recompute_step: &mut recompute,
        breaker_policy: &policy,
        breaker_enabled: true,
        initial_attempt: attempt(0, 4, 1),
    })
    .await?;
    assert!(matches!(
        decision,
        FrontierCommitCoordinatorDecision::StoreReadDegraded { .. }
    ));
    assert_eq!(read_failure.attempts.load(Ordering::SeqCst), 0);

    let commit_failure = ScriptedFrontierStore::new([ScriptedCommit::Error]);
    let mut load_context = replay_context()?;
    let decision = commit_frontier_with_recompute_for_test(FrontierCommitCoordinatorInput {
        store: &commit_failure,
        load_context: &mut load_context,
        recompute_step: &mut recompute,
        breaker_policy: &policy,
        breaker_enabled: true,
        initial_attempt: attempt(0, 4, 4),
    })
    .await?;
    assert!(matches!(
        decision,
        FrontierCommitCoordinatorDecision::StoreCommitDegraded { .. }
    ));
    assert_eq!(commit_failure.attempts.load(Ordering::SeqCst), 1);
    assert_eq!(commit_failure.failure_inserts.load(Ordering::SeqCst), 1);
    Ok(())
}

#[tokio::test]
async fn rejected_no_candidate_open_breaker_and_ledger_exhaustion_are_bounded() -> Result<()> {
    let policy = FrontierStoreBreakerPolicy::default();

    let rejected = ScriptedFrontierStore::new([ScriptedCommit::Rejected]);
    let mut load_context = replay_context()?;
    let mut recompute = ChargingRecomputeStep {
        attempts: VecDeque::new(),
        calls: 0,
    };
    let decision = commit_frontier_with_recompute_for_test(FrontierCommitCoordinatorInput {
        store: &rejected,
        load_context: &mut load_context,
        recompute_step: &mut recompute,
        breaker_policy: &policy,
        breaker_enabled: true,
        initial_attempt: attempt(0, 4, 5),
    })
    .await?;
    assert!(matches!(
        decision,
        FrontierCommitCoordinatorDecision::Rejected { .. }
    ));
    assert_eq!(rejected.attempts.load(Ordering::SeqCst), 1);

    let no_candidate = ScriptedFrontierStore::new([ScriptedCommit::Conflict(token(4))]);
    let mut load_context = replay_context()?;
    let mut recompute = ChargingRecomputeStep {
        attempts: VecDeque::from([None]),
        calls: 0,
    };
    let decision = commit_frontier_with_recompute_for_test(FrontierCommitCoordinatorInput {
        store: &no_candidate,
        load_context: &mut load_context,
        recompute_step: &mut recompute,
        breaker_policy: &policy,
        breaker_enabled: true,
        initial_attempt: attempt(0, 4, 6),
    })
    .await?;
    assert!(matches!(
        decision,
        FrontierCommitCoordinatorDecision::NoCandidateAfterRecompute { .. }
    ));
    assert_eq!(no_candidate.attempts.load(Ordering::SeqCst), 1);

    let open_record = FrontierStoreBreakerRecord {
        session_id: session_id(),
        state: FrontierStoreBreakerState::Open,
        reason: Some(FrontierStoreFailureKind::CommitFailed),
        consecutive_failures: 3,
        opened_at: Some(OffsetDateTime::UNIX_EPOCH),
        half_open_probe_started_at: None,
        updated_at: OffsetDateTime::UNIX_EPOCH,
    };
    let open = ScriptedFrontierStore::with_breaker(open_record);
    let mut load_context = replay_context()?;
    let decision = commit_frontier_with_recompute_for_test(FrontierCommitCoordinatorInput {
        store: &open,
        load_context: &mut load_context,
        recompute_step: &mut recompute,
        breaker_policy: &policy,
        breaker_enabled: true,
        initial_attempt: attempt(0, 4, 7),
    })
    .await?;
    assert!(matches!(
        decision,
        FrontierCommitCoordinatorDecision::BreakerOpen { .. }
    ));
    assert_eq!(open.attempts.load(Ordering::SeqCst), 0);

    let exhausted = ScriptedFrontierStore::new([
        ScriptedCommit::Conflict(token(4)),
        ScriptedCommit::Conflict(token(8)),
    ]);
    let mut load_context = replay_context_pages(1)?;
    let mut recompute = ChargingRecomputeStep {
        attempts: VecDeque::from([Some(attempt(4, 8, 8)), Some(attempt(8, 12, 9))]),
        calls: 0,
    };
    let decision = commit_frontier_with_recompute_for_test(FrontierCommitCoordinatorInput {
        store: &exhausted,
        load_context: &mut load_context,
        recompute_step: &mut recompute,
        breaker_policy: &policy,
        breaker_enabled: true,
        initial_attempt: attempt(0, 4, 10),
    })
    .await?;
    assert!(matches!(
        decision,
        FrontierCommitCoordinatorDecision::StoreReadDegraded { .. }
    ));
    assert_eq!(exhausted.attempts.load(Ordering::SeqCst), 2);
    assert_eq!(load_context.ledger().consumed_pages(), 1);
    Ok(())
}

#[tokio::test]
async fn conflict_reload_failure_records_typed_read_failure_without_blind_cas() -> Result<()> {
    let store = ScriptedFrontierStore::new([ScriptedCommit::Conflict(token(4))]);
    let policy = FrontierStoreBreakerPolicy::default();
    let mut load_context = replay_context()?;
    let mut recompute = FailingReloadStep;
    let decision = commit_frontier_with_recompute_for_test(FrontierCommitCoordinatorInput {
        store: &store,
        load_context: &mut load_context,
        recompute_step: &mut recompute,
        breaker_policy: &policy,
        breaker_enabled: true,
        initial_attempt: attempt(0, 4, 11),
    })
    .await?;
    assert!(matches!(
        decision,
        FrontierCommitCoordinatorDecision::StoreReadDegraded { .. }
    ));
    assert_eq!(store.attempts.load(Ordering::SeqCst), 1);
    assert_eq!(store.failure_inserts.load(Ordering::SeqCst), 1);
    Ok(())
}

fn replay_context() -> Result<ReplayInvocationLoadContext> {
    replay_context_pages(4)
}

fn replay_context_pages(max_pages: usize) -> Result<ReplayInvocationLoadContext> {
    Ok(ReplayInvocationLoadContext::new(ReplayLoadSnapshot::new(
        None,
        ReplayLoadTarget::Through(20),
        ReplayLoadBudget::new(20, max_pages, 1024, 256)?,
    )?))
}
fn token(frontier: i64) -> SessionProjectionRowToken {
    SessionProjectionRowToken {
        session_id: session_id(),
        workspace_id: "workspace-m3".to_owned(),
        projection_id: SessionContextProjectionId(Uuid::from_u128(100 + frontier as u128)),
        through_sequence_no: frontier,
    }
}
fn attempt(previous: i64, frontier: i64, ordinal: u128) -> FrontierCommitAttempt {
    let projection_id = SessionContextProjectionId(Uuid::from_u128(200 + ordinal));
    FrontierCommitAttempt {
        attempt_id: FrontierStoreAttemptId(Uuid::from_u128(300 + ordinal)),
        observed_at: OffsetDateTime::UNIX_EPOCH + time::Duration::seconds(ordinal as i64),
        command: FrontierCommitCommand {
            expected: if previous == 0 {
                ExpectedFrontier::Absent {
                    session_id: session_id(),
                    workspace_id: "workspace-m3".to_owned(),
                }
            } else {
                ExpectedFrontier::Present {
                    session_id: session_id(),
                    workspace_id: "workspace-m3".to_owned(),
                    projection_id: token(previous).projection_id,
                    through_sequence_no: previous,
                }
            },
            candidate_projection: SessionContextProjectionRecord {
                projection_id: projection_id.clone(),
                session_id: session_id(),
                workspace_id: "workspace-m3".to_owned(),
                through_sequence_no: frontier,
                source_first_sequence_no: 1,
                source_last_sequence_no: frontier,
                source_event_count: frontier as usize,
                compression_reason: "deterministic_frontier_v1".to_owned(),
                compressed_transcript: "{}".to_owned(),
                created_at: OffsetDateTime::UNIX_EPOCH,
                updated_at: OffsetDateTime::UNIX_EPOCH,
            },
            candidate_checkpoint: CompactionCheckpointRecord {
                evidence: CompactionCheckpointEvidence {
                    checkpoint_id: CompactionCheckpointId(Uuid::from_u128(400 + ordinal)),
                    session_id: session_id(),
                    layer: CompressionLayer::PromptReplay,
                    trigger_reason: "deterministic_frontier_v1".to_owned(),
                    source_sequence_start: previous + 1,
                    source_sequence_end: frontier,
                    input_bytes: 100,
                    output_bytes: 50,
                    input_units: 25,
                    output_units: 10,
                    retention_policy: "retain".to_owned(),
                    dropped_policy: "drop".to_owned(),
                    created_at: OffsetDateTime::UNIX_EPOCH,
                    source_projection_id: Some(projection_id.0.to_string()),
                    retry_attempt_id: None,
                },
            },
        },
    }
}
fn session_id() -> SessionId {
    SessionId(Uuid::from_u128(1))
}
