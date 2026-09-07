use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Mutex,
};

use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_app::{
    freeze_frontier_invocation_for_test, repair_quarantined_projection_for_test,
    select_frontier_messages_for_test, BoundedFrontierRecomputeStepForTest,
    EphemeralFrontierValidationForTest, FrontierCandidateRegistryForTest, FrontierCommitAttempt,
    FrontierCommitCoordinatorDecision, FrontierCommitCoordinatorEvidence,
    FrontierConflictRecomputeStep, FrontierOwnedPlanInputForTest,
    FrontierRecomputePlanSourceForTest, QuarantinedProjectionRepairInputForTest,
    QuarantinedProjectionRepairResultForTest, ReplayProjectionDecodeStatus, ReplayWindowLoadOutput,
    ReplayWindowLoadRequest, ReplayWindowLoader, ValidatedFrontierCandidateForTest,
};
use zen_agent_domain::{
    CompactionCheckpointEvidence, CompactionCheckpointId, CompactionCheckpointRecord,
    CompressionLayer, FrontierMessageSelection, FrontierStoreAttemptId,
    FrontierStoreFailureEvidence, ModelMessage, ProjectionRepairEvidenceId,
    ProjectionRepairEvidenceRecord, ProjectionRepairReason, ReplayInvocationLoadContext,
    ReplayLoadBudget, SessionContextProjectionId, SessionContextProjectionRecord, SessionId,
    SourceSequenceRange, ToolOutputContextProjectionRecord,
};
use zen_agent_ports::{
    ContextProjectionStorePort, ExpectedFrontier, FrontierCommitCommand,
    FrontierCommitRejectionReason, ProjectionRepairCommand, ProjectionRepairOutcome,
    SessionProjectionRowToken, SessionRuntimeEventSummary,
};

#[test]
fn committed_projection_id_selects_exact_registered_candidate() -> Result<()> {
    let protected = ModelMessage::system("protected");
    let mut registry = FrontierCandidateRegistryForTest::default();
    registry.register(
        candidate(1, "initial-candidate", &protected),
        std::slice::from_ref(&protected),
    )?;
    registry.register(
        candidate(2, "recomputed-candidate", &protected),
        std::slice::from_ref(&protected),
    )?;

    let selected = select_frontier_messages_for_test(
        &advanced(2, 1),
        &registry,
        &[ModelMessage::user("pre-frontier")],
        None,
    )?;
    assert_eq!(
        selected.selection,
        FrontierMessageSelection::RecomputedCommitted
    );
    assert!(selected
        .messages
        .iter()
        .any(|message| message.content == "recomputed-candidate"));
    assert!(!selected
        .messages
        .iter()
        .any(|message| message.content == "initial-candidate"));
    assert!(selected.messages.contains(&protected));
    assert_eq!(selected.persisted_projection_id, Some(projection_id(2)));
    assert_eq!(selected.candidate_projection_id, Some(projection_id(2)));
    Ok(())
}

#[test]
fn non_advanced_outcomes_preserve_pre_frontier_messages() -> Result<()> {
    let registry = FrontierCandidateRegistryForTest::default();
    let pre = vec![ModelMessage::user("pre-frontier")];
    let decisions = [
        FrontierCommitCoordinatorDecision::Rejected {
            reason: FrontierCommitRejectionReason::CoverageMismatch,
            evidence: evidence(0, 1),
        },
        FrontierCommitCoordinatorDecision::ConflictExhausted {
            current: Some(token(9)),
            evidence: evidence(2, 3),
        },
        FrontierCommitCoordinatorDecision::NoCandidateAfterRecompute {
            evidence: evidence(1, 1),
        },
        FrontierCommitCoordinatorDecision::StoreReadDegraded {
            evidence: evidence(0, 0),
        },
    ];
    for decision in decisions {
        let selected = select_frontier_messages_for_test(&decision, &registry, &pre, None)?;
        assert_eq!(selected.selection, FrontierMessageSelection::PreFrontier);
        assert_eq!(selected.messages, pre);
    }
    Ok(())
}

#[test]
fn commit_degradation_uses_only_independently_validated_ephemeral_candidate() -> Result<()> {
    let decision = FrontierCommitCoordinatorDecision::StoreCommitDegraded {
        failure_kind: zen_agent_domain::FrontierStoreFailureKind::CommitFailed,
        evidence: evidence(0, 1),
    };
    let pre = vec![ModelMessage::user("pre-frontier")];
    let valid = EphemeralFrontierValidationForTest {
        messages: vec![ModelMessage::assistant("ephemeral")],
        independently_validated: true,
    };
    let selected = select_frontier_messages_for_test(
        &decision,
        &FrontierCandidateRegistryForTest::default(),
        &pre,
        Some(&valid),
    )?;
    assert_eq!(selected.selection, FrontierMessageSelection::Ephemeral);
    let failed = EphemeralFrontierValidationForTest {
        independently_validated: false,
        ..valid
    };
    let selected = select_frontier_messages_for_test(
        &decision,
        &FrontierCandidateRegistryForTest::default(),
        &pre,
        Some(&failed),
    )?;
    assert_eq!(selected.selection, FrontierMessageSelection::PreFrontier);
    Ok(())
}

#[test]
fn missing_committed_candidate_is_an_integrity_error() {
    let error = select_frontier_messages_for_test(
        &advanced(7, 0),
        &FrontierCandidateRegistryForTest::default(),
        &[ModelMessage::user("pre-frontier")],
        None,
    )
    .expect_err("missing candidate must not silently fall back");
    assert!(error.to_string().contains("committed candidate"));
}

#[tokio::test]
async fn quarantined_repair_matrix_preserves_identity_and_routes_by_frontier() -> Result<()> {
    let store = RepairStore::default();
    let repaired =
        repair_quarantined_projection_for_test(&store, repair_input(4, true, false)).await?;
    assert!(matches!(
        repaired,
        QuarantinedProjectionRepairResultForTest::Repaired { .. }
    ));
    assert_eq!(store.repairs.load(Ordering::SeqCst), 1);
    let command = store
        .last
        .lock()
        .expect("repair command")
        .clone()
        .expect("recorded repair");
    assert_eq!(command.repaired_projection.projection_id, projection_id(40));
    assert_eq!(command.repaired_projection.through_sequence_no, 4);
    assert_eq!(command.repaired_projection.source_first_sequence_no, 1);
    assert_eq!(command.repaired_projection.source_event_count, 4);
    assert_eq!(command.repaired_projection.created_at, fixed_time(4));

    assert!(matches!(
        repair_quarantined_projection_for_test(&store, repair_input(6, true, false)).await?,
        QuarantinedProjectionRepairResultForTest::AdvanceRequired
    ));
    assert!(matches!(
        repair_quarantined_projection_for_test(&store, repair_input(3, true, false)).await?,
        QuarantinedProjectionRepairResultForTest::Deferred
    ));
    assert!(matches!(
        repair_quarantined_projection_for_test(&store, repair_input(4, false, false)).await?,
        QuarantinedProjectionRepairResultForTest::IntegrityError
    ));
    assert!(matches!(
        repair_quarantined_projection_for_test(&store, repair_input(4, true, true)).await?,
        QuarantinedProjectionRepairResultForTest::IntegrityError
    ));
    assert_eq!(store.repairs.load(Ordering::SeqCst), 1);
    Ok(())
}

#[tokio::test]
async fn recompute_stops_without_loading_when_winner_covers_frozen_target() -> Result<()> {
    let prepared = freeze_frontier_invocation_for_test(
        zen_agent_domain::FrontierRuntimeMode::Bounded,
        session_id(),
        SessionRuntimeEventSummary {
            event_count: 4,
            last_sequence_no: Some(4),
            last_event_kind: None,
            last_recorded_at: None,
        },
        ReplayProjectionDecodeStatus::Absent,
        ReplayLoadBudget::new(8, 3, 4096, 1024)?,
    )?;
    let loader = NeverLoader(AtomicUsize::new(0));
    let mut source = NeverPlanSource;
    let mut registry = FrontierCandidateRegistryForTest::default();
    let mut step = BoundedFrontierRecomputeStepForTest {
        frozen: &prepared,
        loader: &loader,
        source: &mut source,
        identities: &[],
        candidates: &mut registry,
        protected_messages: &[],
        metadata_page_limit: 4,
    };
    let mut context = ReplayInvocationLoadContext::new(prepared.snapshot);
    let next = step
        .reload_and_recompute(Some(token(4)), &mut context, 1)
        .await?;
    assert!(next.is_none());
    assert_eq!(loader.0.load(Ordering::SeqCst), 0);
    assert_eq!(context.ledger().consumed_pages(), 0);
    Ok(())
}

struct NeverLoader(AtomicUsize);

#[async_trait]
impl ReplayWindowLoader for NeverLoader {
    async fn load_window(
        &self,
        _invocation: &mut ReplayInvocationLoadContext,
        _request: ReplayWindowLoadRequest,
    ) -> Result<ReplayWindowLoadOutput> {
        self.0.fetch_add(1, Ordering::SeqCst);
        anyhow::bail!("winner-covered target must not load")
    }
}

struct NeverPlanSource;

#[async_trait]
impl FrontierRecomputePlanSourceForTest for NeverPlanSource {
    async fn build_recompute_plan(
        &mut self,
        _winner: Option<&SessionProjectionRowToken>,
        _replay: &ReplayWindowLoadOutput,
    ) -> Result<Option<FrontierOwnedPlanInputForTest>> {
        anyhow::bail!("winner-covered target must not plan")
    }
}

#[derive(Default)]
struct RepairStore {
    repairs: AtomicUsize,
    last: Mutex<Option<ProjectionRepairCommand>>,
}

#[async_trait]
impl ContextProjectionStorePort for RepairStore {
    async fn compare_and_repair_session_projection(
        &self,
        command: ProjectionRepairCommand,
    ) -> Result<ProjectionRepairOutcome> {
        self.repairs.fetch_add(1, Ordering::SeqCst);
        *self.last.lock().expect("repair command") = Some(command.clone());
        Ok(ProjectionRepairOutcome::Repaired {
            projection_id: command.repaired_projection.projection_id,
            through_sequence_no: command.repaired_projection.through_sequence_no,
            repair_id: command.repair_evidence.repair_id,
        })
    }

    async fn insert_frontier_store_failure(
        &self,
        evidence: FrontierStoreFailureEvidence,
    ) -> Result<FrontierStoreFailureEvidence> {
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
}

fn candidate(
    id: u128,
    marker: &str,
    protected: &ModelMessage,
) -> ValidatedFrontierCandidateForTest {
    ValidatedFrontierCandidateForTest {
        attempt: attempt(id),
        messages: vec![ModelMessage::assistant(marker), protected.clone()],
        durable_range: SourceSequenceRange::new(1, 4).expect("range"),
        protected_digest: "protected-digest".to_owned(),
    }
}

fn advanced(id: u128, recomputes: u8) -> FrontierCommitCoordinatorDecision {
    FrontierCommitCoordinatorDecision::Advanced {
        projection_id: projection_id(id),
        through_sequence_no: 4,
        evidence: evidence(recomputes, recomputes + 1),
    }
}

fn evidence(recompute_count: u8, attempt_count: u8) -> FrontierCommitCoordinatorEvidence {
    FrontierCommitCoordinatorEvidence {
        last_attempt_id: FrontierStoreAttemptId(Uuid::from_u128(900)),
        attempt_count,
        recompute_count,
        expected_frontier: None,
        candidate_frontier: 4,
        current_frontier: None,
        breaker_reason: None,
    }
}

fn attempt(id: u128) -> FrontierCommitAttempt {
    let projection = projection(id, 4);
    FrontierCommitAttempt {
        command: FrontierCommitCommand {
            expected: ExpectedFrontier::Absent {
                session_id: session_id(),
                workspace_id: "workspace".to_owned(),
            },
            candidate_projection: projection,
            candidate_checkpoint: checkpoint(id),
        },
        attempt_id: FrontierStoreAttemptId(Uuid::from_u128(id + 100)),
        observed_at: fixed_time(id as i64),
    }
}

fn repair_input(
    rebuilt_through: i64,
    trusted_token: bool,
    sequence_gap: bool,
) -> QuarantinedProjectionRepairInputForTest {
    let token = SessionProjectionRowToken {
        session_id: session_id(),
        workspace_id: "workspace".to_owned(),
        projection_id: projection_id(40),
        through_sequence_no: 4,
    };
    let mut rebuilt = projection(40, rebuilt_through);
    rebuilt.source_event_count = rebuilt_through as usize;
    rebuilt.source_last_sequence_no = rebuilt_through;
    rebuilt.created_at = fixed_time(4);
    QuarantinedProjectionRepairInputForTest {
        trusted_token,
        sequence_gap,
        token: token.clone(),
        rebuilt_projection: rebuilt,
        repair_evidence: ProjectionRepairEvidenceRecord {
            repair_id: ProjectionRepairEvidenceId(Uuid::from_u128(500)),
            session_id: token.session_id,
            workspace_id: token.workspace_id,
            projection_id: token.projection_id,
            through_sequence_no: 4,
            source_first_sequence_no: 1,
            source_last_sequence_no: 4,
            source_event_count: 4,
            reason: ProjectionRepairReason::MalformedDeterministicPayload,
            created_at: fixed_time(20),
        },
        failure_evidence: None,
    }
}

fn projection(id: u128, through: i64) -> SessionContextProjectionRecord {
    SessionContextProjectionRecord {
        projection_id: projection_id(id),
        session_id: session_id(),
        workspace_id: "workspace".to_owned(),
        through_sequence_no: through,
        source_first_sequence_no: 1,
        source_last_sequence_no: through,
        source_event_count: through as usize,
        compression_reason: "deterministic_frontier_v1".to_owned(),
        compressed_transcript: "{}".to_owned(),
        created_at: fixed_time(id as i64),
        updated_at: fixed_time(id as i64),
    }
}

fn checkpoint(id: u128) -> CompactionCheckpointRecord {
    CompactionCheckpointRecord {
        evidence: CompactionCheckpointEvidence {
            checkpoint_id: CompactionCheckpointId(Uuid::from_u128(id)),
            session_id: session_id(),
            layer: CompressionLayer::PromptReplay,
            trigger_reason: "deterministic_frontier_v1".to_owned(),
            source_sequence_start: 1,
            source_sequence_end: 4,
            input_bytes: 4,
            output_bytes: 2,
            input_units: 4,
            output_units: 2,
            retention_policy: "frontier_summary_v1".to_owned(),
            dropped_policy: "folded_contiguous_prefix".to_owned(),
            created_at: fixed_time(id as i64),
            source_projection_id: Some(projection_id(id).0.to_string()),
            retry_attempt_id: None,
        },
    }
}

fn token(through: i64) -> SessionProjectionRowToken {
    SessionProjectionRowToken {
        session_id: session_id(),
        workspace_id: "workspace".to_owned(),
        projection_id: projection_id(through as u128),
        through_sequence_no: through,
    }
}
fn session_id() -> SessionId {
    SessionId(Uuid::from_u128(1))
}
fn projection_id(id: u128) -> SessionContextProjectionId {
    SessionContextProjectionId(Uuid::from_u128(id))
}
fn fixed_time(seconds: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(seconds).expect("time")
}
