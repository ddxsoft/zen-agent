use std::path::PathBuf;

use anyhow::Result;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::{SqliteFrontierFaultPoint, SqliteRuntimeStateStore};
use zen_agent_domain::{
    CompactionCheckpointEvidence, CompactionCheckpointId, CompactionCheckpointRecord,
    CompressionLayer, SessionContextProjectionId, SessionContextProjectionRecord, SessionId,
    SessionLifecycleState, SessionRecord,
};
use zen_agent_ports::{
    ContextProjectionStorePort, ExpectedFrontier, FrontierCommitCommand, FrontierCommitOutcome,
    SessionStorePort,
};

#[tokio::test]
async fn sqlite_absent_and_present_advances_commit_projection_and_checkpoint_together() -> Result<()>
{
    let (store, db_url) = seeded_store("advance").await?;
    let first = command(
        ExpectedFrontier::Absent {
            session_id: fixed_session_id(),
            workspace_id: "workspace-m3".to_owned(),
        },
        1,
        4,
        10,
    );
    assert!(matches!(
        store
            .compare_and_advance_session_frontier(first.clone())
            .await?,
        FrontierCommitOutcome::Advanced {
            through_sequence_no: 4,
            ..
        }
    ));
    let second = command(
        ExpectedFrontier::Present {
            session_id: fixed_session_id(),
            workspace_id: "workspace-m3".to_owned(),
            projection_id: first.candidate_projection.projection_id.clone(),
            through_sequence_no: 4,
        },
        5,
        8,
        11,
    );
    assert!(matches!(
        store
            .compare_and_advance_session_frontier(second.clone())
            .await?,
        FrontierCommitOutcome::Advanced {
            through_sequence_no: 8,
            ..
        }
    ));
    assert_eq!(
        store
            .get_latest_session_projection(&fixed_session_id())
            .await?,
        Some(second.candidate_projection.clone())
    );
    assert!(store
        .get_frontier_checkpoint_by_projection_id(&second.candidate_projection.projection_id)
        .await?
        .is_some());
    assert_eq!(runtime_truth_count(&db_url).await?, 0);
    Ok(())
}

#[tokio::test]
async fn sqlite_stale_and_nonmonotonic_commands_write_nothing() -> Result<()> {
    let (store, db_url) = seeded_store("reject").await?;
    let first = command(
        ExpectedFrontier::Absent {
            session_id: fixed_session_id(),
            workspace_id: "workspace-m3".to_owned(),
        },
        1,
        4,
        20,
    );
    store
        .compare_and_advance_session_frontier(first.clone())
        .await?;
    let before = projection_and_checkpoint_counts(&db_url).await?;
    assert!(matches!(
        store
            .compare_and_advance_session_frontier(first.clone())
            .await?,
        FrontierCommitOutcome::Conflict { .. }
    ));
    let mut invalid = command(
        ExpectedFrontier::Present {
            session_id: fixed_session_id(),
            workspace_id: "workspace-m3".to_owned(),
            projection_id: first.candidate_projection.projection_id.clone(),
            through_sequence_no: 4,
        },
        5,
        8,
        21,
    );
    invalid.candidate_projection.through_sequence_no = 4;
    invalid.candidate_projection.source_last_sequence_no = 4;
    assert!(matches!(
        store.compare_and_advance_session_frontier(invalid).await?,
        FrontierCommitOutcome::Rejected { .. }
    ));
    assert_eq!(projection_and_checkpoint_counts(&db_url).await?, before);
    assert_eq!(runtime_truth_count(&db_url).await?, 0);
    Ok(())
}

#[tokio::test]
async fn every_advance_fault_rolls_back_projection_checkpoint_and_truth() -> Result<()> {
    for (ordinal, point) in [
        SqliteFrontierFaultPoint::AfterExpectedValidation,
        SqliteFrontierFaultPoint::AfterProjectionWrite,
        SqliteFrontierFaultPoint::AfterCheckpointInsert,
        SqliteFrontierFaultPoint::BeforeAdvanceCommit,
    ]
    .into_iter()
    .enumerate()
    {
        let (store, db_url) = seeded_store(&format!("fault-{ordinal}")).await?;
        insert_runtime_truth_fixture(&db_url).await?;
        let truth_before = runtime_truth_snapshot(&db_url).await?;
        assert_eq!(truth_before.0, 1);
        store.set_frontier_fault_for_test(point);
        let result = store
            .compare_and_advance_session_frontier(command(
                ExpectedFrontier::Absent {
                    session_id: fixed_session_id(),
                    workspace_id: "workspace-m3".to_owned(),
                },
                1,
                4,
                30 + ordinal as u128,
            ))
            .await;
        assert!(result.is_err(), "fault point {point:?}");
        store.set_frontier_fault_for_test(SqliteFrontierFaultPoint::None);
        assert_eq!(projection_and_checkpoint_counts(&db_url).await?, (0, 0));
        assert_eq!(runtime_truth_snapshot(&db_url).await?, truth_before);
        drop(store);
        let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
        assert!(reopened
            .get_latest_session_projection(&fixed_session_id())
            .await?
            .is_none());
    }
    Ok(())
}

#[tokio::test]
async fn concurrent_absent_writers_produce_one_winner_and_one_conflict() -> Result<()> {
    let (store, db_url) = seeded_store("concurrent").await?;
    let left = store.clone();
    let right = store.clone();
    let left_command = command(
        ExpectedFrontier::Absent {
            session_id: fixed_session_id(),
            workspace_id: "workspace-m3".to_owned(),
        },
        1,
        4,
        50,
    );
    let right_command = command(
        ExpectedFrontier::Absent {
            session_id: fixed_session_id(),
            workspace_id: "workspace-m3".to_owned(),
        },
        1,
        6,
        51,
    );
    let (left_outcome, right_outcome) = tokio::join!(
        left.compare_and_advance_session_frontier(left_command),
        right.compare_and_advance_session_frontier(right_command)
    );
    let outcomes = [left_outcome?, right_outcome?];
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| matches!(outcome, FrontierCommitOutcome::Advanced { .. }))
            .count(),
        1
    );
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| matches!(outcome, FrontierCommitOutcome::Conflict { .. }))
            .count(),
        1
    );
    assert_eq!(projection_and_checkpoint_counts(&db_url).await?, (1, 1));
    assert_eq!(runtime_truth_count(&db_url).await?, 0);
    Ok(())
}

#[tokio::test]
async fn corrupt_current_coverage_is_degraded_without_any_write() -> Result<()> {
    let (store, db_url) = seeded_store("corrupt-current").await?;
    let first = command(
        ExpectedFrontier::Absent {
            session_id: fixed_session_id(),
            workspace_id: "workspace-m3".to_owned(),
        },
        1,
        4,
        60,
    );
    store
        .compare_and_advance_session_frontier(first.clone())
        .await?;
    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    sqlx::query("UPDATE session_context_projections SET source_last_sequence_no = 3")
        .execute(&pool)
        .await?;
    let before = projection_and_checkpoint_counts(&db_url).await?;
    let second = command(
        ExpectedFrontier::Present {
            session_id: fixed_session_id(),
            workspace_id: "workspace-m3".to_owned(),
            projection_id: first.candidate_projection.projection_id,
            through_sequence_no: 4,
        },
        5,
        8,
        61,
    );
    assert!(store
        .compare_and_advance_session_frontier(second)
        .await
        .is_err());
    assert_eq!(projection_and_checkpoint_counts(&db_url).await?, before);
    Ok(())
}

async fn seeded_store(name: &str) -> Result<(SqliteRuntimeStateStore, String)> {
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
    Ok((store, db_url))
}

fn command(
    expected: ExpectedFrontier,
    delta_start: i64,
    frontier: i64,
    identity: u128,
) -> FrontierCommitCommand {
    let projection_id = SessionContextProjectionId(Uuid::from_u128(identity));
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
                checkpoint_id: CompactionCheckpointId(Uuid::from_u128(identity + 100)),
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

async fn projection_and_checkpoint_counts(db_url: &str) -> Result<(i64, i64)> {
    let pool = sqlx::SqlitePool::connect(db_url).await?;
    Ok((
        sqlx::query_scalar("SELECT COUNT(*) FROM session_context_projections")
            .fetch_one(&pool)
            .await?,
        sqlx::query_scalar("SELECT COUNT(*) FROM compaction_checkpoints")
            .fetch_one(&pool)
            .await?,
    ))
}

async fn runtime_truth_count(db_url: &str) -> Result<i64> {
    let pool = sqlx::SqlitePool::connect(db_url).await?;
    Ok(sqlx::query_scalar("SELECT COUNT(*) FROM runtime_events")
        .fetch_one(&pool)
        .await?)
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

async fn insert_runtime_truth_fixture(db_url: &str) -> Result<()> {
    let pool = sqlx::SqlitePool::connect(db_url).await?;
    sqlx::query(
        "INSERT INTO runtime_events
         (event_id, session_id, sequence_no, event_kind, payload_json, recorded_at)
         VALUES (?1, ?2, 1, 'UserPromptSubmitted', '{}', '1970-01-01T00:00:00Z')",
    )
    .bind(Uuid::from_u128(900).to_string())
    .bind(fixed_session_id().0.to_string())
    .execute(&pool)
    .await?;
    Ok(())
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
    sqlite_url_from_path(path)
}
fn sqlite_url_from_path(path: PathBuf) -> String {
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}
