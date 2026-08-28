use std::{collections::HashMap, sync::Mutex};

use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    CompactionCheckpointEvidence, CompactionCheckpointId, CompactionCheckpointRecord,
    CompressionLayer, LlmCompactionAttemptRecord, LlmCompactionBreakerRecord,
    ProjectionRepairEvidenceId, ProjectionRepairEvidenceRecord, ProjectionRepairReason,
    SessionContextProjectionId, SessionContextProjectionRecord, SessionId,
    ToolOutputContextProjectionRecord,
};
use zen_agent_ports::{
    ContextProjectionStorePort, ExpectedFrontier, FrontierCommitCommand, FrontierCommitOutcome,
    FrontierCommitRejectionReason, ProjectionRepairCommand, ProjectionRepairOutcome,
    ProjectionRepairRejectionReason, SessionProjectionRowToken,
};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct State {
    projection: Option<SessionContextProjectionRecord>,
    checkpoints: HashMap<SessionContextProjectionId, CompactionCheckpointRecord>,
    repairs: Vec<ProjectionRepairEvidenceRecord>,
}

#[derive(Debug, Default)]
struct InMemoryAtomicFrontierStore {
    state: Mutex<State>,
}

impl InMemoryAtomicFrontierStore {
    fn snapshot(&self) -> State {
        self.state.lock().expect("frontier state").clone()
    }
}

fn row_token(projection: &SessionContextProjectionRecord) -> SessionProjectionRowToken {
    SessionProjectionRowToken {
        session_id: projection.session_id.clone(),
        workspace_id: projection.workspace_id.clone(),
        projection_id: projection.projection_id.clone(),
        through_sequence_no: projection.through_sequence_no,
    }
}

fn expected_matches(
    expected: &ExpectedFrontier,
    current: Option<&SessionContextProjectionRecord>,
) -> bool {
    match (expected, current) {
        (
            ExpectedFrontier::Absent {
                session_id,
                workspace_id,
            },
            None,
        ) => !workspace_id.trim().is_empty() && session_id == &fixed_session_id(),
        (
            ExpectedFrontier::Present {
                session_id,
                workspace_id,
                projection_id,
                through_sequence_no,
            },
            Some(current),
        ) => {
            session_id == &current.session_id
                && workspace_id == &current.workspace_id
                && projection_id == &current.projection_id
                && through_sequence_no == &current.through_sequence_no
        }
        _ => false,
    }
}

fn checkpoint_links_candidate(command: &FrontierCommitCommand) -> bool {
    let evidence = &command.candidate_checkpoint.evidence;
    let projection_id = command.candidate_projection.projection_id.0.to_string();
    evidence.layer == CompressionLayer::PromptReplay
        && evidence.trigger_reason == "deterministic_frontier_v1"
        && evidence.session_id == command.candidate_projection.session_id
        && evidence.source_sequence_end == command.candidate_projection.through_sequence_no
        && evidence.source_projection_id.as_deref() == Some(projection_id.as_str())
}

fn validate_commit(
    command: &FrontierCommitCommand,
    current: Option<&SessionContextProjectionRecord>,
) -> Result<(), FrontierCommitRejectionReason> {
    let candidate = &command.candidate_projection;
    if candidate.validate().is_err() {
        return Err(FrontierCommitRejectionReason::CoverageMismatch);
    }
    let (session_id, workspace_id, previous_frontier, previous_count) = match &command.expected {
        ExpectedFrontier::Absent {
            session_id,
            workspace_id,
        } => (session_id, workspace_id, 0, 0),
        ExpectedFrontier::Present {
            session_id,
            workspace_id,
            through_sequence_no,
            ..
        } => (
            session_id,
            workspace_id,
            *through_sequence_no,
            current.map_or(0, |value| value.source_event_count),
        ),
    };
    if &candidate.session_id != session_id || &candidate.workspace_id != workspace_id {
        return Err(FrontierCommitRejectionReason::IdentityMismatch);
    }
    if candidate.through_sequence_no <= previous_frontier {
        return Err(FrontierCommitRejectionReason::CandidateNotMonotonic);
    }
    if command.candidate_checkpoint.validate().is_err()
        || command.candidate_checkpoint.evidence.layer != CompressionLayer::PromptReplay
        || command.candidate_checkpoint.evidence.trigger_reason != "deterministic_frontier_v1"
    {
        return Err(FrontierCommitRejectionReason::InvalidCheckpointKind);
    }
    if !checkpoint_links_candidate(command) {
        return Err(FrontierCommitRejectionReason::ProjectionLinkageMismatch);
    }
    let expected_delta_start = previous_frontier
        .checked_add(1)
        .ok_or(FrontierCommitRejectionReason::CheckpointDeltaMismatch)?;
    let checkpoint = &command.candidate_checkpoint.evidence;
    if checkpoint.source_sequence_start != expected_delta_start {
        return Err(FrontierCommitRejectionReason::CheckpointDeltaMismatch);
    }
    let delta_count = checkpoint
        .source_sequence_end
        .checked_sub(checkpoint.source_sequence_start)
        .and_then(|value| value.checked_add(1))
        .and_then(|value| usize::try_from(value).ok())
        .ok_or(FrontierCommitRejectionReason::CheckpointDeltaMismatch)?;
    if candidate.source_first_sequence_no != 1
        || candidate.source_last_sequence_no != candidate.through_sequence_no
        || candidate.source_event_count != previous_count + delta_count
    {
        return Err(FrontierCommitRejectionReason::CoverageMismatch);
    }
    Ok(())
}

#[async_trait]
impl ContextProjectionStorePort for InMemoryAtomicFrontierStore {
    async fn compare_and_advance_session_frontier(
        &self,
        command: FrontierCommitCommand,
    ) -> Result<FrontierCommitOutcome> {
        let mut state = self.state.lock().expect("frontier state");
        if !expected_matches(&command.expected, state.projection.as_ref()) {
            return Ok(FrontierCommitOutcome::Conflict {
                current: state.projection.as_ref().map(row_token),
            });
        }
        if let Err(reason) = validate_commit(&command, state.projection.as_ref()) {
            return Ok(FrontierCommitOutcome::Rejected { reason });
        }
        let projection = command.candidate_projection;
        let checkpoint = command.candidate_checkpoint;
        state
            .checkpoints
            .insert(projection.projection_id.clone(), checkpoint.clone());
        state.projection = Some(projection.clone());
        Ok(FrontierCommitOutcome::Advanced {
            projection_id: projection.projection_id,
            through_sequence_no: projection.through_sequence_no,
            checkpoint_id: checkpoint.evidence.checkpoint_id,
        })
    }

    async fn get_frontier_checkpoint_by_projection_id(
        &self,
        projection_id: &SessionContextProjectionId,
    ) -> Result<Option<CompactionCheckpointRecord>> {
        Ok(self
            .state
            .lock()
            .expect("frontier state")
            .checkpoints
            .get(projection_id)
            .cloned())
    }

    async fn compare_and_repair_session_projection(
        &self,
        command: ProjectionRepairCommand,
    ) -> Result<ProjectionRepairOutcome> {
        let mut state = self.state.lock().expect("frontier state");
        let Some(current) = state.projection.as_ref() else {
            return Ok(ProjectionRepairOutcome::Conflict { current: None });
        };
        if !expected_matches(&command.expected, Some(current)) {
            return Ok(ProjectionRepairOutcome::Conflict {
                current: Some(row_token(current)),
            });
        }
        if !matches!(command.expected, ExpectedFrontier::Present { .. }) {
            return Ok(ProjectionRepairOutcome::Rejected {
                reason: ProjectionRepairRejectionReason::ExpectedPresentRequired,
            });
        }
        let repaired = &command.repaired_projection;
        if repaired.projection_id != current.projection_id
            || repaired.session_id != current.session_id
            || repaired.workspace_id != current.workspace_id
        {
            return Ok(ProjectionRepairOutcome::Rejected {
                reason: ProjectionRepairRejectionReason::IdentityChanged,
            });
        }
        if repaired.through_sequence_no != current.through_sequence_no
            || repaired.source_first_sequence_no != current.source_first_sequence_no
            || repaired.source_last_sequence_no != current.source_last_sequence_no
            || repaired.source_event_count != current.source_event_count
        {
            return Ok(ProjectionRepairOutcome::Rejected {
                reason: ProjectionRepairRejectionReason::CoverageChanged,
            });
        }
        if repaired.created_at != current.created_at {
            return Ok(ProjectionRepairOutcome::Rejected {
                reason: ProjectionRepairRejectionReason::CreatedAtChanged,
            });
        }
        let evidence = &command.repair_evidence;
        if evidence.validate().is_err()
            || evidence.session_id != repaired.session_id
            || evidence.workspace_id != repaired.workspace_id
            || evidence.projection_id != repaired.projection_id
            || evidence.through_sequence_no != repaired.through_sequence_no
        {
            return Ok(ProjectionRepairOutcome::Rejected {
                reason: ProjectionRepairRejectionReason::EvidenceMismatch,
            });
        }
        let projection_id = repaired.projection_id.clone();
        let through_sequence_no = repaired.through_sequence_no;
        let repair_id = evidence.repair_id.clone();
        state.projection = Some(repaired.clone());
        state.repairs.push(evidence.clone());
        Ok(ProjectionRepairOutcome::Repaired {
            projection_id,
            through_sequence_no,
            repair_id,
        })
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
        Ok(self.snapshot().projection)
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

fn fixed_session_id() -> SessionId {
    SessionId(Uuid::from_u128(1))
}
fn fixed_time(ordinal: i64) -> OffsetDateTime {
    OffsetDateTime::UNIX_EPOCH + time::Duration::seconds(ordinal)
}
fn projection_id_for(frontier: i64) -> SessionContextProjectionId {
    SessionContextProjectionId(Uuid::from_u128(100 + frontier as u128))
}
fn checkpoint_id_for(frontier: i64) -> CompactionCheckpointId {
    CompactionCheckpointId(Uuid::from_u128(200 + frontier as u128))
}

fn command(expected: ExpectedFrontier, delta_start: i64, frontier: i64) -> FrontierCommitCommand {
    let projection_id = projection_id_for(frontier);
    FrontierCommitCommand {
        expected,
        candidate_projection: SessionContextProjectionRecord {
            projection_id: projection_id.clone(),
            session_id: fixed_session_id(),
            workspace_id: "workspace-m3".to_owned(),
            through_sequence_no: frontier,
            source_first_sequence_no: 1,
            source_last_sequence_no: frontier,
            source_event_count: frontier as usize,
            compression_reason: "deterministic_frontier_v1".to_owned(),
            compressed_transcript: format!("{{\"frontier\":{frontier}}}"),
            created_at: fixed_time(frontier),
            updated_at: fixed_time(frontier),
        },
        candidate_checkpoint: CompactionCheckpointRecord {
            evidence: CompactionCheckpointEvidence {
                checkpoint_id: checkpoint_id_for(frontier),
                session_id: fixed_session_id(),
                layer: CompressionLayer::PromptReplay,
                trigger_reason: "deterministic_frontier_v1".to_owned(),
                source_sequence_start: delta_start,
                source_sequence_end: frontier,
                input_bytes: 100,
                output_bytes: 50,
                input_units: 25,
                output_units: 10,
                retention_policy: "retain_frontier".to_owned(),
                dropped_policy: "drop_folded_delta".to_owned(),
                created_at: fixed_time(frontier),
                source_projection_id: Some(projection_id.0.to_string()),
                retry_attempt_id: None,
            },
        },
    }
}

fn absent_command(bootstrap_start: i64, frontier: i64) -> FrontierCommitCommand {
    command(
        ExpectedFrontier::Absent {
            session_id: fixed_session_id(),
            workspace_id: "workspace-m3".to_owned(),
        },
        bootstrap_start,
        frontier,
    )
}
fn present_command_from(committed: &FrontierCommitCommand, frontier: i64) -> FrontierCommitCommand {
    command(
        ExpectedFrontier::Present {
            session_id: committed.candidate_projection.session_id.clone(),
            workspace_id: committed.candidate_projection.workspace_id.clone(),
            projection_id: committed.candidate_projection.projection_id.clone(),
            through_sequence_no: committed.candidate_projection.through_sequence_no,
        },
        committed.candidate_projection.through_sequence_no + 1,
        frontier,
    )
}

#[tokio::test]
async fn absent_then_present_advance_is_atomic_and_exactly_linked() -> Result<()> {
    let store = InMemoryAtomicFrontierStore::default();
    let first = absent_command(1, 4);
    assert!(matches!(
        store
            .compare_and_advance_session_frontier(first.clone())
            .await?,
        FrontierCommitOutcome::Advanced {
            through_sequence_no: 4,
            ..
        }
    ));
    assert!(matches!(
        store
            .compare_and_advance_session_frontier(first.clone())
            .await?,
        FrontierCommitOutcome::Conflict { .. }
    ));
    let second = present_command_from(&first, 8);
    assert!(matches!(
        store
            .compare_and_advance_session_frontier(second.clone())
            .await?,
        FrontierCommitOutcome::Advanced {
            through_sequence_no: 8,
            ..
        }
    ));
    assert!(store
        .get_frontier_checkpoint_by_projection_id(&second.candidate_projection.projection_id)
        .await?
        .is_some());
    Ok(())
}

#[tokio::test]
async fn stale_and_non_monotonic_candidates_write_nothing() -> Result<()> {
    let store = InMemoryAtomicFrontierStore::default();
    let first = absent_command(1, 8);
    store
        .compare_and_advance_session_frontier(first.clone())
        .await?;
    let before = store.snapshot();
    let mut stale = present_command_from(&first, 10);
    if let ExpectedFrontier::Present {
        through_sequence_no,
        ..
    } = &mut stale.expected
    {
        *through_sequence_no = 7;
    }
    assert!(matches!(
        store.compare_and_advance_session_frontier(stale).await?,
        FrontierCommitOutcome::Conflict { .. }
    ));
    let mut non_monotonic = present_command_from(&first, 9);
    non_monotonic.candidate_projection.through_sequence_no = 8;
    non_monotonic.candidate_projection.source_last_sequence_no = 8;
    assert!(matches!(
        store
            .compare_and_advance_session_frontier(non_monotonic)
            .await?,
        FrontierCommitOutcome::Rejected {
            reason: FrontierCommitRejectionReason::CandidateNotMonotonic
        }
    ));
    assert_eq!(store.snapshot(), before);
    Ok(())
}

#[tokio::test]
async fn same_frontier_repair_preserves_checkpoint_and_identity() -> Result<()> {
    let store = InMemoryAtomicFrontierStore::default();
    let first = absent_command(1, 4);
    store
        .compare_and_advance_session_frontier(first.clone())
        .await?;
    let mut repaired = first.candidate_projection.clone();
    repaired.compressed_transcript = "{\"repaired\":true}".to_owned();
    repaired.updated_at = fixed_time(20);
    let repair = ProjectionRepairCommand {
        expected: row_token(&first.candidate_projection).into(),
        repaired_projection: repaired.clone(),
        repair_evidence: ProjectionRepairEvidenceRecord {
            repair_id: ProjectionRepairEvidenceId(Uuid::from_u128(300)),
            session_id: repaired.session_id.clone(),
            workspace_id: repaired.workspace_id.clone(),
            projection_id: repaired.projection_id.clone(),
            through_sequence_no: 4,
            source_first_sequence_no: 1,
            source_last_sequence_no: 4,
            source_event_count: 4,
            reason: ProjectionRepairReason::MalformedDeterministicPayload,
            created_at: fixed_time(20),
        },
    };
    assert!(matches!(
        store.compare_and_repair_session_projection(repair).await?,
        ProjectionRepairOutcome::Repaired { .. }
    ));
    assert_eq!(store.snapshot().projection, Some(repaired));
    assert_eq!(store.snapshot().checkpoints.len(), 1);
    Ok(())
}
