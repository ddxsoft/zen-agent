use anyhow::{Context, Result};
use std::sync::atomic::Ordering;
use zen_agent_domain::{
    CompactionCheckpointRecord, CompressionLayer, FrontierProjectionPayloadV1,
    FrontierStoreBreakerRecord, FrontierStoreBreakerState, FrontierStoreFailureEvidence,
    FrontierStoreFailureKind, SessionContextProjectionId, SessionId,
};
use zen_agent_ports::{
    ExpectedFrontier, FrontierCommitCommand, FrontierCommitOutcome, FrontierCommitRejectionReason,
    ProjectionRepairCommand, ProjectionRepairOutcome, ProjectionRepairRejectionReason,
    SessionProjectionRowToken,
};

use super::context_projection_store::map_compaction_checkpoint_row;
use super::session_store::{format_timestamp, parse_timestamp};
use super::SqliteRuntimeStateStore;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum SqliteFrontierFaultPoint {
    None = 0,
    AfterExpectedValidation = 1,
    AfterProjectionWrite = 2,
    AfterCheckpointInsert = 3,
    BeforeAdvanceCommit = 4,
    AfterRepairProjectionWrite = 5,
    AfterRepairEvidenceInsert = 6,
    BeforeRepairCommit = 7,
}

#[derive(Debug)]
struct StoredFrontier {
    token: SessionProjectionRowToken,
    record: zen_agent_domain::SessionContextProjectionRecord,
    source_first_sequence_no: i64,
    source_last_sequence_no: i64,
    source_event_count: usize,
    created_at: time::OffsetDateTime,
}

impl SqliteRuntimeStateStore {
    #[doc(hidden)]
    pub fn set_frontier_fault_for_test(&self, point: SqliteFrontierFaultPoint) {
        self.frontier_fault.store(point as u8, Ordering::SeqCst);
    }

    fn fail_at_configured_frontier_point(&self, point: SqliteFrontierFaultPoint) -> Result<()> {
        if self.frontier_fault.load(Ordering::SeqCst) == point as u8 {
            anyhow::bail!("injected frontier store fault")
        }
        Ok(())
    }

    pub(crate) async fn compare_and_advance_frontier(
        &self,
        command: FrontierCommitCommand,
    ) -> Result<FrontierCommitOutcome> {
        if let Err(reason) = validate_frontier_commit_command(&command) {
            return Ok(FrontierCommitOutcome::Rejected { reason });
        }
        let candidate = &command.candidate_projection;
        let mut transaction = self.pool.begin().await?;
        let current = load_stored_frontier(&mut transaction, &candidate.session_id).await?;
        if !expected_matches(&command.expected, current.as_ref()) {
            transaction.rollback().await?;
            return Ok(FrontierCommitOutcome::Conflict {
                current: current.map(|value| value.token),
            });
        }
        let workspace = sqlx::query_scalar::<_, String>(
            "SELECT workspace_id FROM sessions WHERE session_id = ?1",
        )
        .bind(candidate.session_id.0.to_string())
        .fetch_optional(&mut *transaction)
        .await?;
        if workspace.as_ref() != Some(&candidate.workspace_id) {
            transaction.rollback().await?;
            return Ok(FrontierCommitOutcome::Rejected {
                reason: FrontierCommitRejectionReason::IdentityMismatch,
            });
        }
        if let Some(stored) = &current {
            let record = &stored.record;
            if record.compression_reason == "deterministic_frontier_v1" {
                let checkpoint =
                    load_checkpoint(&mut transaction, &record.projection_id, Some(record))
                        .await?
                        .ok_or_else(|| anyhow::anyhow!("missing frontier checkpoint"))?;
                FrontierProjectionPayloadV1::validate_checkpoint(record, &checkpoint)?;
            }
        }
        if load_checkpoint(&mut transaction, &candidate.projection_id, None)
            .await?
            .is_some()
        {
            transaction.rollback().await?;
            return Ok(FrontierCommitOutcome::Rejected {
                reason: FrontierCommitRejectionReason::ProjectionLinkageMismatch,
            });
        }
        if let Err(reason) = validate_coverage(&command, current.as_ref()) {
            transaction.rollback().await?;
            return Ok(FrontierCommitOutcome::Rejected { reason });
        }
        self.fail_at_configured_frontier_point(SqliteFrontierFaultPoint::AfterExpectedValidation)?;

        let updated = match &command.expected {
            ExpectedFrontier::Absent { .. } => sqlx::query(
                r#"INSERT INTO session_context_projections (
                       projection_id, session_id, workspace_id, through_sequence_no,
                       source_first_sequence_no, source_last_sequence_no, source_event_count,
                       compression_reason, compressed_transcript, payload_encoding,
                       created_at, updated_at
                   ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9,
                             'deterministic_frontier_json_v1', ?10, ?11)"#,
            )
            .bind(candidate.projection_id.0.to_string())
            .bind(candidate.session_id.0.to_string())
            .bind(candidate.workspace_id.clone())
            .bind(candidate.through_sequence_no)
            .bind(candidate.source_first_sequence_no)
            .bind(candidate.source_last_sequence_no)
            .bind(i64::try_from(candidate.source_event_count)?)
            .bind(candidate.compression_reason.clone())
            .bind(candidate.compressed_transcript.clone())
            .bind(format_timestamp(candidate.created_at)?)
            .bind(format_timestamp(candidate.updated_at)?)
            .execute(&mut *transaction)
            .await?
            .rows_affected(),
            ExpectedFrontier::Present {
                session_id,
                workspace_id,
                projection_id,
                through_sequence_no,
            } => sqlx::query(
                r#"UPDATE session_context_projections SET
                       projection_id = ?1, through_sequence_no = ?2,
                       source_first_sequence_no = ?3, source_last_sequence_no = ?4,
                       source_event_count = ?5, compression_reason = ?6,
                       compressed_transcript = ?7,
                       payload_encoding = 'deterministic_frontier_json_v1',
                       created_at = ?8, updated_at = ?9
                   WHERE session_id = ?10 AND workspace_id = ?11
                     AND projection_id = ?12 AND through_sequence_no = ?13"#,
            )
            .bind(candidate.projection_id.0.to_string())
            .bind(candidate.through_sequence_no)
            .bind(candidate.source_first_sequence_no)
            .bind(candidate.source_last_sequence_no)
            .bind(i64::try_from(candidate.source_event_count)?)
            .bind(candidate.compression_reason.clone())
            .bind(candidate.compressed_transcript.clone())
            .bind(format_timestamp(candidate.created_at)?)
            .bind(format_timestamp(candidate.updated_at)?)
            .bind(session_id.0.to_string())
            .bind(workspace_id)
            .bind(projection_id.0.to_string())
            .bind(*through_sequence_no)
            .execute(&mut *transaction)
            .await?
            .rows_affected(),
        };
        if updated != 1 {
            transaction.rollback().await?;
            return Ok(FrontierCommitOutcome::Conflict { current: None });
        }
        self.fail_at_configured_frontier_point(SqliteFrontierFaultPoint::AfterProjectionWrite)?;
        insert_checkpoint(&mut transaction, &command.candidate_checkpoint).await?;
        self.fail_at_configured_frontier_point(SqliteFrontierFaultPoint::AfterCheckpointInsert)?;
        self.fail_at_configured_frontier_point(SqliteFrontierFaultPoint::BeforeAdvanceCommit)?;
        transaction.commit().await?;
        Ok(FrontierCommitOutcome::Advanced {
            projection_id: candidate.projection_id.clone(),
            through_sequence_no: candidate.through_sequence_no,
            checkpoint_id: command.candidate_checkpoint.evidence.checkpoint_id.clone(),
        })
    }

    pub(crate) async fn compare_and_repair_frontier(
        &self,
        command: ProjectionRepairCommand,
    ) -> Result<ProjectionRepairOutcome> {
        if let Err(reason) = validate_projection_repair_command(&command) {
            return Ok(ProjectionRepairOutcome::Rejected { reason });
        }
        let repaired = &command.repaired_projection;
        let mut transaction = self.pool.begin().await?;
        let current = load_stored_frontier(&mut transaction, &repaired.session_id).await?;
        if !expected_matches(&command.expected, current.as_ref()) {
            transaction.rollback().await?;
            return Ok(ProjectionRepairOutcome::Conflict {
                current: current.map(|value| value.token),
            });
        }
        let current = current.expect("present expected state matched a row");
        if let Err(reason) = validate_repair_against_current(&command, &current) {
            transaction.rollback().await?;
            return Ok(ProjectionRepairOutcome::Rejected { reason });
        }
        let checkpoint =
            load_checkpoint(&mut transaction, &repaired.projection_id, Some(repaired)).await?;
        if checkpoint.as_ref().is_none_or(|checkpoint| {
            FrontierProjectionPayloadV1::validate_checkpoint(repaired, checkpoint).is_err()
        }) {
            transaction.rollback().await?;
            return Ok(ProjectionRepairOutcome::Rejected {
                reason: ProjectionRepairRejectionReason::EvidenceMismatch,
            });
        }
        let ExpectedFrontier::Present {
            session_id,
            workspace_id,
            projection_id,
            through_sequence_no,
        } = &command.expected
        else {
            unreachable!("repair validation requires present expected state")
        };
        let updated = sqlx::query(
            r#"UPDATE session_context_projections SET
                   compression_reason = ?1, compressed_transcript = ?2,
                   payload_encoding = 'deterministic_frontier_json_v1', updated_at = ?3
               WHERE session_id = ?4 AND workspace_id = ?5
                 AND projection_id = ?6 AND through_sequence_no = ?7"#,
        )
        .bind(repaired.compression_reason.clone())
        .bind(repaired.compressed_transcript.clone())
        .bind(format_timestamp(repaired.updated_at)?)
        .bind(session_id.0.to_string())
        .bind(workspace_id)
        .bind(projection_id.0.to_string())
        .bind(*through_sequence_no)
        .execute(&mut *transaction)
        .await?
        .rows_affected();
        if updated != 1 {
            transaction.rollback().await?;
            return Ok(ProjectionRepairOutcome::Conflict { current: None });
        }
        self.fail_at_configured_frontier_point(
            SqliteFrontierFaultPoint::AfterRepairProjectionWrite,
        )?;
        insert_repair_evidence(&mut transaction, &command.repair_evidence).await?;
        self.fail_at_configured_frontier_point(
            SqliteFrontierFaultPoint::AfterRepairEvidenceInsert,
        )?;
        self.fail_at_configured_frontier_point(SqliteFrontierFaultPoint::BeforeRepairCommit)?;
        transaction.commit().await?;
        Ok(ProjectionRepairOutcome::Repaired {
            projection_id: repaired.projection_id.clone(),
            through_sequence_no: repaired.through_sequence_no,
            repair_id: command.repair_evidence.repair_id.clone(),
        })
    }

    pub(crate) async fn load_frontier_checkpoint_by_projection_id(
        &self,
        projection_id: &SessionContextProjectionId,
    ) -> Result<Option<CompactionCheckpointRecord>> {
        load_checkpoint(&mut *self.pool.acquire().await?, projection_id, None).await
    }

    pub(crate) async fn load_frontier_store_breaker(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<FrontierStoreBreakerRecord>> {
        use sqlx::Row;
        let row = sqlx::query(
            r#"SELECT session_id, state, reason, consecutive_failures,
                      opened_at, half_open_probe_started_at, updated_at
               FROM frontier_store_breakers WHERE session_id = ?1"#,
        )
        .bind(session_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(|row| {
            let record = FrontierStoreBreakerRecord {
                session_id: SessionId(uuid::Uuid::parse_str(
                    row.try_get::<&str, _>("session_id")?,
                )?),
                state: parse_frontier_breaker_state(row.try_get::<&str, _>("state")?)?,
                reason: row
                    .try_get::<Option<&str>, _>("reason")?
                    .map(parse_frontier_failure_kind)
                    .transpose()?,
                consecutive_failures: u32::try_from(
                    row.try_get::<i64, _>("consecutive_failures")?,
                )?,
                opened_at: row
                    .try_get::<Option<&str>, _>("opened_at")?
                    .map(parse_timestamp)
                    .transpose()?,
                half_open_probe_started_at: row
                    .try_get::<Option<&str>, _>("half_open_probe_started_at")?
                    .map(parse_timestamp)
                    .transpose()?,
                updated_at: parse_timestamp(row.try_get::<&str, _>("updated_at")?)?,
            };
            record.validate()?;
            Ok(record)
        })
        .transpose()
    }

    pub(crate) async fn persist_frontier_store_breaker(
        &self,
        record: FrontierStoreBreakerRecord,
    ) -> Result<FrontierStoreBreakerRecord> {
        record.validate()?;
        sqlx::query(
            r#"INSERT INTO frontier_store_breakers (
                   session_id, state, reason, consecutive_failures,
                   opened_at, half_open_probe_started_at, updated_at
               ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
               ON CONFLICT(session_id) DO UPDATE SET
                   state = excluded.state, reason = excluded.reason,
                   consecutive_failures = excluded.consecutive_failures,
                   opened_at = excluded.opened_at,
                   half_open_probe_started_at = excluded.half_open_probe_started_at,
                   updated_at = excluded.updated_at"#,
        )
        .bind(record.session_id.0.to_string())
        .bind(record.state.as_str())
        .bind(record.reason.map(|reason| reason.as_str().to_owned()))
        .bind(i64::from(record.consecutive_failures))
        .bind(record.opened_at.map(format_timestamp).transpose()?)
        .bind(
            record
                .half_open_probe_started_at
                .map(format_timestamp)
                .transpose()?,
        )
        .bind(format_timestamp(record.updated_at)?)
        .execute(&self.pool)
        .await?;
        Ok(record)
    }

    pub(crate) async fn persist_frontier_store_failure(
        &self,
        evidence: FrontierStoreFailureEvidence,
    ) -> Result<FrontierStoreFailureEvidence> {
        evidence.validate()?;
        sqlx::query(
            r#"INSERT INTO frontier_store_failures (
                   attempt_id, session_id, projection_id, operation, failure_kind,
                   expected_frontier, candidate_frontier, created_at
               ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)"#,
        )
        .bind(evidence.attempt_id.0.to_string())
        .bind(evidence.session_id.0.to_string())
        .bind(
            evidence
                .projection_id
                .as_ref()
                .map(|projection_id| projection_id.0.to_string()),
        )
        .bind(evidence.operation.as_str())
        .bind(evidence.failure_kind.as_str())
        .bind(evidence.expected_frontier)
        .bind(evidence.candidate_frontier)
        .bind(format_timestamp(evidence.created_at)?)
        .execute(&self.pool)
        .await?;
        Ok(evidence)
    }
}

fn parse_frontier_breaker_state(value: &str) -> Result<FrontierStoreBreakerState> {
    match value {
        "closed" => Ok(FrontierStoreBreakerState::Closed),
        "open" => Ok(FrontierStoreBreakerState::Open),
        "half_open" => Ok(FrontierStoreBreakerState::HalfOpen),
        "operator_disabled" => Ok(FrontierStoreBreakerState::OperatorDisabled),
        other => anyhow::bail!("unknown frontier store breaker state: {other}"),
    }
}

fn parse_frontier_failure_kind(value: &str) -> Result<FrontierStoreFailureKind> {
    match value {
        "projection_read_failed" => Ok(FrontierStoreFailureKind::ProjectionReadFailed),
        "checkpoint_lookup_failed" => Ok(FrontierStoreFailureKind::CheckpointLookupFailed),
        "transaction_failed" => Ok(FrontierStoreFailureKind::TransactionFailed),
        "commit_failed" => Ok(FrontierStoreFailureKind::CommitFailed),
        "repair_failed" => Ok(FrontierStoreFailureKind::RepairFailed),
        other => anyhow::bail!("unknown frontier store failure kind: {other}"),
    }
}

fn validate_frontier_commit_command(
    command: &FrontierCommitCommand,
) -> std::result::Result<(), FrontierCommitRejectionReason> {
    let candidate = &command.candidate_projection;
    if candidate.validate().is_err() {
        return Err(FrontierCommitRejectionReason::CoverageMismatch);
    }
    let (session_id, workspace_id, previous_frontier) = match &command.expected {
        ExpectedFrontier::Absent {
            session_id,
            workspace_id,
        } => (session_id, workspace_id, 0),
        ExpectedFrontier::Present {
            session_id,
            workspace_id,
            through_sequence_no,
            ..
        } => (session_id, workspace_id, *through_sequence_no),
    };
    if workspace_id.trim().is_empty()
        || &candidate.session_id != session_id
        || &candidate.workspace_id != workspace_id
    {
        return Err(FrontierCommitRejectionReason::IdentityMismatch);
    }
    if candidate.through_sequence_no <= previous_frontier {
        return Err(FrontierCommitRejectionReason::CandidateNotMonotonic);
    }
    let checkpoint = &command.candidate_checkpoint;
    if checkpoint.validate().is_err()
        || checkpoint.evidence.layer != CompressionLayer::PromptReplay
        || checkpoint.evidence.trigger_reason != "deterministic_frontier_v1"
    {
        return Err(FrontierCommitRejectionReason::InvalidCheckpointKind);
    }
    if FrontierProjectionPayloadV1::validate_checkpoint(candidate, checkpoint).is_err() {
        return Err(FrontierCommitRejectionReason::ProjectionLinkageMismatch);
    }
    Ok(())
}

fn validate_coverage(
    command: &FrontierCommitCommand,
    current: Option<&StoredFrontier>,
) -> std::result::Result<(), FrontierCommitRejectionReason> {
    let candidate = &command.candidate_projection;
    let checkpoint = &command.candidate_checkpoint.evidence;
    let (previous_frontier, previous_count, cumulative_start) =
        current.map_or((0, 0, candidate.source_first_sequence_no), |value| {
            (
                value.token.through_sequence_no,
                value.source_event_count,
                value.source_first_sequence_no,
            )
        });
    let expected_delta_start = previous_frontier
        .checked_add(1)
        .ok_or(FrontierCommitRejectionReason::CheckpointDeltaMismatch)?;
    if checkpoint.source_sequence_start != expected_delta_start
        || checkpoint.source_sequence_end != candidate.through_sequence_no
    {
        return Err(FrontierCommitRejectionReason::CheckpointDeltaMismatch);
    }
    let payload = FrontierProjectionPayloadV1::decode_record(candidate)
        .map_err(|_| FrontierCommitRejectionReason::CoverageMismatch)?;
    if let Some(previous) =
        current.filter(|v| v.record.compression_reason != "deterministic_frontier_v1")
    {
        let prefix = payload
            .legacy_prefix()
            .filter(|fact| fact.source_range.end == previous_frontier)
            .ok_or(FrontierCommitRejectionReason::CoverageMismatch)?;
        // The fold normalizes legacy line endings, trimming each line. Do
        // not let a stale plan silently substitute a different legacy body.
        let original = previous
            .record
            .compressed_transcript
            .split(['\r', '\n'])
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        if prefix.value != original {
            return Err(FrontierCommitRejectionReason::CoverageMismatch);
        }
    } else if let Some(previous) = current {
        let previous_payload = FrontierProjectionPayloadV1::decode_record(&previous.record)
            .map_err(|_| FrontierCommitRejectionReason::CoverageMismatch)?;
        if previous_payload.legacy_prefix() != payload.legacy_prefix() {
            return Err(FrontierCommitRejectionReason::CoverageMismatch);
        }
    }
    let delta_count = checkpoint
        .source_sequence_end
        .checked_sub(checkpoint.source_sequence_start)
        .and_then(|distance| distance.checked_add(1))
        .and_then(|count| usize::try_from(count).ok())
        .ok_or(FrontierCommitRejectionReason::CheckpointDeltaMismatch)?;
    let expected_count = previous_count
        .checked_add(delta_count)
        .ok_or(FrontierCommitRejectionReason::CoverageMismatch)?;
    if candidate.source_first_sequence_no != cumulative_start
        || candidate.source_last_sequence_no != candidate.through_sequence_no
        || candidate.source_event_count != expected_count
    {
        return Err(FrontierCommitRejectionReason::CoverageMismatch);
    }
    Ok(())
}

fn validate_projection_repair_command(
    command: &ProjectionRepairCommand,
) -> std::result::Result<(), ProjectionRepairRejectionReason> {
    let ExpectedFrontier::Present {
        session_id,
        workspace_id,
        projection_id,
        through_sequence_no: _,
    } = &command.expected
    else {
        return Err(ProjectionRepairRejectionReason::ExpectedPresentRequired);
    };
    let repaired = &command.repaired_projection;
    if repaired.validate().is_err() {
        return Err(ProjectionRepairRejectionReason::CoverageChanged);
    }
    if repaired.compression_reason != "deterministic_frontier_v1"
        || &repaired.session_id != session_id
        || &repaired.workspace_id != workspace_id
        || &repaired.projection_id != projection_id
    {
        return Err(ProjectionRepairRejectionReason::IdentityChanged);
    }
    let evidence = &command.repair_evidence;
    if evidence.validate().is_err()
        || evidence.session_id != repaired.session_id
        || evidence.workspace_id != repaired.workspace_id
        || evidence.projection_id != repaired.projection_id
        || evidence.through_sequence_no != repaired.through_sequence_no
        || evidence.source_first_sequence_no != repaired.source_first_sequence_no
        || evidence.source_last_sequence_no != repaired.source_last_sequence_no
        || evidence.source_event_count != repaired.source_event_count
    {
        return Err(ProjectionRepairRejectionReason::EvidenceMismatch);
    }
    Ok(())
}

fn validate_repair_against_current(
    command: &ProjectionRepairCommand,
    current: &StoredFrontier,
) -> std::result::Result<(), ProjectionRepairRejectionReason> {
    let repaired = &command.repaired_projection;
    if repaired.projection_id != current.token.projection_id
        || repaired.session_id != current.token.session_id
        || repaired.workspace_id != current.token.workspace_id
    {
        return Err(ProjectionRepairRejectionReason::IdentityChanged);
    }
    if repaired.through_sequence_no != current.token.through_sequence_no
        || repaired.source_first_sequence_no != current.source_first_sequence_no
        || repaired.source_last_sequence_no != current.source_last_sequence_no
        || repaired.source_event_count != current.source_event_count
    {
        return Err(ProjectionRepairRejectionReason::CoverageChanged);
    }
    if repaired.created_at != current.created_at {
        return Err(ProjectionRepairRejectionReason::CreatedAtChanged);
    }
    Ok(())
}

fn expected_matches(expected: &ExpectedFrontier, current: Option<&StoredFrontier>) -> bool {
    match (expected, current) {
        (ExpectedFrontier::Absent { .. }, None) => true,
        (
            ExpectedFrontier::Present {
                session_id,
                workspace_id,
                projection_id,
                through_sequence_no,
            },
            Some(current),
        ) => {
            session_id == &current.token.session_id
                && workspace_id == &current.token.workspace_id
                && projection_id == &current.token.projection_id
                && through_sequence_no == &current.token.through_sequence_no
        }
        _ => false,
    }
}

async fn load_stored_frontier(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    session_id: &SessionId,
) -> Result<Option<StoredFrontier>> {
    let row = sqlx::query(
        r#"SELECT projection_id, session_id, workspace_id, through_sequence_no,
                  source_first_sequence_no, source_last_sequence_no,
                  source_event_count, compression_reason, compressed_transcript, payload_encoding, created_at, updated_at
           FROM session_context_projections WHERE session_id = ?1"#,
    )
    .bind(session_id.0.to_string())
    .fetch_optional(&mut **transaction)
    .await?;
    row.map(|row| {
        let envelope = super::context_projection_store::map_projection_envelope_row(row)?;
        let stored = StoredFrontier {
            token: envelope.token.clone(),
            source_first_sequence_no: envelope.source_first_sequence_no,
            source_last_sequence_no: envelope.source_last_sequence_no,
            source_event_count: envelope.source_event_count,
            created_at: envelope.created_at,
            record: envelope.into(),
        };
        let count = stored
            .source_last_sequence_no
            .checked_sub(stored.source_first_sequence_no)
            .and_then(|distance| distance.checked_add(1))
            .and_then(|count| usize::try_from(count).ok());
        if stored.token.workspace_id.trim().is_empty()
            || stored.token.through_sequence_no < 1
            || stored.source_first_sequence_no < 1
            || stored.source_last_sequence_no != stored.token.through_sequence_no
            || count != Some(stored.source_event_count)
        {
            anyhow::bail!("stored frontier coverage metadata is invalid");
        }
        Ok(stored)
    })
    .transpose()
}

async fn insert_checkpoint(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    checkpoint: &CompactionCheckpointRecord,
) -> Result<()> {
    let evidence = &checkpoint.evidence;
    sqlx::query(
        r#"INSERT INTO compaction_checkpoints (
               checkpoint_id, session_id, layer, trigger_reason,
               source_sequence_start, source_sequence_end,
               input_bytes, output_bytes, input_units, output_units,
               retention_policy, dropped_policy, source_projection_id,
               retry_attempt_id, created_at
           ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10,
                     ?11, ?12, ?13, ?14, ?15)"#,
    )
    .bind(evidence.checkpoint_id.0.to_string())
    .bind(evidence.session_id.0.to_string())
    .bind(evidence.layer.as_str())
    .bind(evidence.trigger_reason.clone())
    .bind(evidence.source_sequence_start)
    .bind(evidence.source_sequence_end)
    .bind(i64::try_from(evidence.input_bytes)?)
    .bind(i64::try_from(evidence.output_bytes)?)
    .bind(i64::try_from(evidence.input_units)?)
    .bind(i64::try_from(evidence.output_units)?)
    .bind(evidence.retention_policy.clone())
    .bind(evidence.dropped_policy.clone())
    .bind(evidence.source_projection_id.clone())
    .bind(evidence.retry_attempt_id.clone())
    .bind(format_timestamp(evidence.created_at)?)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

async fn insert_repair_evidence(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    evidence: &zen_agent_domain::ProjectionRepairEvidenceRecord,
) -> Result<()> {
    sqlx::query(
        r#"INSERT INTO session_projection_repairs (
               repair_id, session_id, workspace_id, projection_id,
               through_sequence_no, source_first_sequence_no,
               source_last_sequence_no, source_event_count, reason, created_at
           ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)"#,
    )
    .bind(evidence.repair_id.0.to_string())
    .bind(evidence.session_id.0.to_string())
    .bind(evidence.workspace_id.clone())
    .bind(evidence.projection_id.0.to_string())
    .bind(evidence.through_sequence_no)
    .bind(evidence.source_first_sequence_no)
    .bind(evidence.source_last_sequence_no)
    .bind(i64::try_from(evidence.source_event_count)?)
    .bind(evidence.reason.as_str())
    .bind(format_timestamp(evidence.created_at)?)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

async fn load_checkpoint(
    connection: &mut sqlx::SqliteConnection,
    projection_id: &SessionContextProjectionId,
    current: Option<&zen_agent_domain::SessionContextProjectionRecord>,
) -> Result<Option<CompactionCheckpointRecord>> {
    let rows = sqlx::query(
        r#"
            SELECT checkpoint_id, session_id, layer, trigger_reason,
                   source_sequence_start, source_sequence_end,
                   input_bytes, output_bytes, input_units, output_units,
                   retention_policy, dropped_policy, source_projection_id,
                   retry_attempt_id, created_at
            FROM compaction_checkpoints
            WHERE source_projection_id = ?1
              AND layer = 'prompt_replay'
              AND trigger_reason = 'deterministic_frontier_v1'
            LIMIT 2
            "#,
    )
    .bind(projection_id.0.to_string())
    .fetch_all(&mut *connection)
    .await?;
    match rows.len() {
        0 => Ok(None),
        1 => {
            let checkpoint =
                map_compaction_checkpoint_row(rows.into_iter().next().expect("one checkpoint row"))
                    .context(zen_agent_ports::UnreadableSessionProjection)?;
            let e = &checkpoint.evidence;
            let prior = sqlx::query_scalar::<_, i64>(
                "SELECT source_sequence_end FROM compaction_checkpoints
                 WHERE session_id = ?1 AND layer = 'prompt_replay'
                   AND trigger_reason = 'deterministic_frontier_v1'
                   AND source_sequence_end < ?2
                 ORDER BY source_sequence_end DESC LIMIT 1",
            )
            .bind(e.session_id.0.to_string())
            .bind(e.source_sequence_end)
            .fetch_optional(&mut *connection)
            .await?;
            // Historical checkpoints outlive their projection rows. Never
            // substitute another projection when looking up a historical ID.
            let fetched;
            let record = if current.is_some() {
                current
            } else {
                fetched = sqlx::query(
                    "SELECT * FROM session_context_projections WHERE projection_id = ?1",
                )
                .bind(projection_id.0.to_string())
                .fetch_optional(&mut *connection)
                .await?
                .map(super::context_projection_store::map_projection_envelope_row)
                .transpose()
                .context(zen_agent_ports::UnreadableSessionProjection)?
                .map(zen_agent_domain::SessionContextProjectionRecord::from);
                fetched.as_ref()
            };
            if let Some(record) = record {
                let payload = FrontierProjectionPayloadV1::decode_record(record)
                    .context(zen_agent_ports::UnreadableSessionProjection)?;
                let prefix_end = payload
                    .legacy_prefix()
                    .map_or(0, |fact| fact.source_range.end);
                if prefix_end >= e.source_sequence_start
                    || prior.unwrap_or(prefix_end) != e.source_sequence_start - 1
                {
                    anyhow::bail!(zen_agent_ports::UnreadableSessionProjection);
                }
            }
            Ok(Some(checkpoint))
        }
        _ => anyhow::bail!(zen_agent_ports::UnreadableSessionProjection),
    }
}
