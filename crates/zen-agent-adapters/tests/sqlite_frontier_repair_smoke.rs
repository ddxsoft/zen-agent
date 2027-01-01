use anyhow::Result;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::{SqliteFrontierFaultPoint, SqliteRuntimeStateStore};
use zen_agent_domain::{
    CompactionCheckpointEvidence, CompactionCheckpointId, CompactionCheckpointRecord,
    CompressionLayer, ProjectionRepairEvidenceId, ProjectionRepairEvidenceRecord,
    ProjectionRepairReason, SessionContextProjectionId, SessionContextProjectionRecord, SessionId,
    SessionLifecycleState, SessionRecord,
};
use zen_agent_ports::{
    ContextProjectionStorePort, ExpectedFrontier, FrontierCommitCommand, ProjectionRepairCommand,
    ProjectionRepairOutcome, SessionProjectionRowToken, SessionStorePort,
};

#[tokio::test]
async fn same_frontier_repair_preserves_identity_coverage_and_checkpoint_linkage() -> Result<()> {
    let (store, db_url, committed) = committed_fixture("repair").await?;
    let checkpoint_before = store
        .get_frontier_checkpoint_by_projection_id(&committed.projection_id)
        .await?
        .expect("checkpoint");
    let truth_before = runtime_truth_snapshot(&db_url).await?;
    assert_eq!(truth_before.0, 1);
    corrupt_payload(&db_url).await?;
    let repaired = repaired_projection(&committed);
    assert!(matches!(
        store
            .compare_and_repair_session_projection(repair_command(
                &committed,
                repaired.clone(),
                300
            ))
            .await?,
        ProjectionRepairOutcome::Repaired {
            through_sequence_no: 4,
            ..
        }
    ));
    let after = store
        .get_latest_session_projection(&fixed_session_id())
        .await?
        .expect("projection");
    assert_eq!(after, repaired);
    zen_agent_domain::FrontierProjectionPayloadV1::validate_checkpoint(&after, &checkpoint_before)?;
    assert_eq!(
        store
            .get_frontier_checkpoint_by_projection_id(&after.projection_id)
            .await?,
        Some(checkpoint_before)
    );
    assert_eq!(counts(&db_url).await?, (1, 1, 1, 1));
    assert_eq!(runtime_truth_snapshot(&db_url).await?, truth_before);
    drop(store);
    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    assert_eq!(
        reopened
            .get_latest_session_projection(&fixed_session_id())
            .await?,
        Some(repaired)
    );
    Ok(())
}

#[tokio::test]
async fn repair_identity_changes_and_stale_tokens_write_nothing() -> Result<()> {
    let (store, db_url, committed) = committed_fixture("repair-reject").await?;
    let before = counts(&db_url).await?;
    let truth_before = runtime_truth_snapshot(&db_url).await?;
    let mut changed = repaired_projection(&committed);
    changed.projection_id = SessionContextProjectionId(Uuid::from_u128(999));
    assert!(matches!(
        store
            .compare_and_repair_session_projection(repair_command(&committed, changed, 301))
            .await?,
        ProjectionRepairOutcome::Rejected { .. }
    ));
    let mut stale = repair_command(&committed, repaired_projection(&committed), 302);
    if let ExpectedFrontier::Present {
        through_sequence_no,
        ..
    } = &mut stale.expected
    {
        *through_sequence_no = 3;
    }
    assert!(matches!(
        store.compare_and_repair_session_projection(stale).await?,
        ProjectionRepairOutcome::Conflict { .. }
    ));
    assert_eq!(counts(&db_url).await?, before);
    assert_eq!(runtime_truth_snapshot(&db_url).await?, truth_before);
    Ok(())
}

#[tokio::test]
async fn every_repair_fault_rolls_back_payload_and_evidence() -> Result<()> {
    for (ordinal, point) in [
        SqliteFrontierFaultPoint::AfterRepairProjectionWrite,
        SqliteFrontierFaultPoint::AfterRepairEvidenceInsert,
        SqliteFrontierFaultPoint::BeforeRepairCommit,
    ]
    .into_iter()
    .enumerate()
    {
        let (store, db_url, committed) =
            committed_fixture(&format!("repair-fault-{ordinal}")).await?;
        corrupt_payload(&db_url).await?;
        let before = counts(&db_url).await?;
        let truth_before = runtime_truth_snapshot(&db_url).await?;
        store.set_frontier_fault_for_test(point);
        assert!(store
            .compare_and_repair_session_projection(repair_command(
                &committed,
                repaired_projection(&committed),
                310 + ordinal as u128
            ))
            .await
            .is_err());
        store.set_frontier_fault_for_test(SqliteFrontierFaultPoint::None);
        assert_eq!(counts(&db_url).await?, before);
        assert_eq!(runtime_truth_snapshot(&db_url).await?, truth_before);
        let loaded = store
            .get_latest_session_projection(&fixed_session_id())
            .await?
            .expect("projection");
        assert_eq!(loaded.compressed_transcript, "malformed");
    }
    Ok(())
}

async fn committed_fixture(
    name: &str,
) -> Result<(
    SqliteRuntimeStateStore,
    String,
    SessionContextProjectionRecord,
)> {
    let db_url = temp_sqlite_database_url(name);
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    store
        .create_session(SessionRecord {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: fixed_session_id(),
            workspace_id: "workspace-m3".to_owned(),
            authorization_root: std::env::temp_dir(),
            working_directory: std::env::temp_dir(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: OffsetDateTime::UNIX_EPOCH,
            updated_at: OffsetDateTime::UNIX_EPOCH,
        })
        .await?;
    insert_runtime_truth_fixture(&db_url).await?;
    let command = advance_command();
    store
        .compare_and_advance_session_frontier(command.clone())
        .await?;
    Ok((store, db_url, command.candidate_projection))
}

fn advance_command() -> FrontierCommitCommand {
    let projection_id = SessionContextProjectionId(Uuid::from_u128(10));
    let frontier = 4;
    let mut summary = zen_agent_domain::DeterministicFoldSummaryV1::empty();
    summary.goal.push(zen_agent_domain::FrontierFact {
        stable_key: "goal".into(),
        value: "progress".into(),
        source_range: zen_agent_domain::SourceSequenceRange::new(1, frontier).unwrap(),
    });
    let encoded = serde_json::to_string(&zen_agent_domain::FrontierProjectionPayloadV1 {
        schema_version: 1,
        source_first_sequence_no: 1,
        source_last_sequence_no: frontier,
        source_event_count: frontier as usize,
        summary,
    })
    .unwrap();
    FrontierCommitCommand {
        expected: ExpectedFrontier::Absent {
            session_id: fixed_session_id(),
            workspace_id: "workspace-m3".to_owned(),
        },
        candidate_projection: SessionContextProjectionRecord {
            projection_id: projection_id.clone(),
            session_id: fixed_session_id(),
            workspace_id: "workspace-m3".to_owned(),
            through_sequence_no: 4,
            source_first_sequence_no: 1,
            source_last_sequence_no: 4,
            source_event_count: 4,
            compression_reason: "deterministic_frontier_v1".to_owned(),
            compressed_transcript: encoded.clone(),
            created_at: fixed_time(4),
            updated_at: fixed_time(4),
        },
        candidate_checkpoint: CompactionCheckpointRecord {
            evidence: CompactionCheckpointEvidence {
                checkpoint_id: CompactionCheckpointId(Uuid::from_u128(110)),
                session_id: fixed_session_id(),
                layer: CompressionLayer::PromptReplay,
                trigger_reason: "deterministic_frontier_v1".to_owned(),
                source_sequence_start: 1,
                source_sequence_end: 4,
                input_bytes: 4096,
                output_bytes: encoded.len(),
                input_units: 1024,
                output_units: encoded.len().div_ceil(4),
                retention_policy: "retain_frontier".to_owned(),
                dropped_policy: "drop_folded_delta".to_owned(),
                created_at: fixed_time(4),
                source_projection_id: Some(projection_id.0.to_string()),
                retry_attempt_id: None,
            },
        },
    }
}

fn repaired_projection(
    committed: &SessionContextProjectionRecord,
) -> SessionContextProjectionRecord {
    let mut repaired = committed.clone();
    repaired.updated_at = fixed_time(20);
    repaired
}

fn repair_command(
    committed: &SessionContextProjectionRecord,
    repaired: SessionContextProjectionRecord,
    id: u128,
) -> ProjectionRepairCommand {
    ProjectionRepairCommand {
        expected: SessionProjectionRowToken {
            session_id: committed.session_id.clone(),
            workspace_id: committed.workspace_id.clone(),
            projection_id: committed.projection_id.clone(),
            through_sequence_no: committed.through_sequence_no,
        }
        .into(),
        repair_evidence: ProjectionRepairEvidenceRecord {
            repair_id: ProjectionRepairEvidenceId(Uuid::from_u128(id)),
            session_id: committed.session_id.clone(),
            workspace_id: committed.workspace_id.clone(),
            projection_id: committed.projection_id.clone(),
            through_sequence_no: 4,
            source_first_sequence_no: 1,
            source_last_sequence_no: 4,
            source_event_count: 4,
            reason: ProjectionRepairReason::MalformedDeterministicPayload,
            created_at: fixed_time(20),
        },
        repaired_projection: repaired,
    }
}

async fn corrupt_payload(db_url: &str) -> Result<()> {
    let pool = sqlx::SqlitePool::connect(db_url).await?;
    sqlx::query("UPDATE session_context_projections SET compressed_transcript = 'malformed'")
        .execute(&pool)
        .await?;
    Ok(())
}
async fn insert_runtime_truth_fixture(db_url: &str) -> Result<()> {
    let pool = sqlx::SqlitePool::connect(db_url).await?;
    sqlx::query(
        "INSERT INTO runtime_events
         (event_id, session_id, sequence_no, event_kind, payload_json, recorded_at)
         VALUES (?1, ?2, 1, 'UserPromptSubmitted', '{}', '1970-01-01T00:00:00Z')",
    )
    .bind(Uuid::from_u128(901).to_string())
    .bind(fixed_session_id().0.to_string())
    .execute(&pool)
    .await?;
    Ok(())
}
async fn counts(db_url: &str) -> Result<(i64, i64, i64, i64)> {
    let pool = sqlx::SqlitePool::connect(db_url).await?;
    Ok((
        sqlx::query_scalar("SELECT COUNT(*) FROM session_context_projections")
            .fetch_one(&pool)
            .await?,
        sqlx::query_scalar("SELECT COUNT(*) FROM compaction_checkpoints")
            .fetch_one(&pool)
            .await?,
        sqlx::query_scalar("SELECT COUNT(*) FROM session_projection_repairs")
            .fetch_one(&pool)
            .await?,
        sqlx::query_scalar("SELECT COUNT(*) FROM runtime_events")
            .fetch_one(&pool)
            .await?,
    ))
}
async fn runtime_truth_snapshot(db_url: &str) -> Result<(i64, String)> {
    let pool = sqlx::SqlitePool::connect(db_url).await?;
    let count = sqlx::query_scalar("SELECT COUNT(*) FROM runtime_events")
        .fetch_one(&pool)
        .await?;
    let digest = sqlx::query_scalar(
        "SELECT COALESCE(hex(group_concat(event_id || ':' || sequence_no || ':' || payload_json, '|')), '')
         FROM (SELECT event_id, sequence_no, payload_json FROM runtime_events
               ORDER BY session_id, sequence_no, event_id)",
    )
    .fetch_one(&pool)
    .await?;
    Ok((count, digest))
}
fn fixed_session_id() -> SessionId {
    SessionId(Uuid::from_u128(1))
}
fn fixed_time(value: i64) -> OffsetDateTime {
    OffsetDateTime::UNIX_EPOCH + time::Duration::seconds(value)
}
fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}

#[tokio::test]
async fn review_atomic_repair_requires_checkpoint_consistency() -> Result<()> {
    let (store, url, committed) = committed_fixture("bad-repair").await?;
    corrupt_payload(&url).await?;
    let mut invalid = repaired_projection(&committed);
    invalid.compressed_transcript = "{}".into();
    let before = counts(&url).await?;
    assert!(matches!(
        store
            .compare_and_repair_session_projection(repair_command(&committed, invalid, 309))
            .await?,
        ProjectionRepairOutcome::Rejected { .. }
    ));
    assert_eq!(counts(&url).await?, before);
    Ok(())
}
