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

#[tokio::test]
async fn invalid_fold_never_advances_checkpoint() -> Result<()> {
    let (a, url) = seeded_store("invalid-fold").await?;
    let b = SqliteRuntimeStateStore::connect(&url).await?;
    let session = fixed_session_id();
    let absent = ExpectedFrontier::Absent {
        session_id: session.clone(),
        workspace_id: "workspace-m3".into(),
    };
    let present = |p: &SessionContextProjectionRecord| ExpectedFrontier::Present {
        session_id: session.clone(),
        workspace_id: p.workspace_id.clone(),
        projection_id: p.projection_id.clone(),
        through_sequence_no: p.through_sequence_no,
    };
    a.compare_and_advance_session_frontier(command(absent, 1, 2, 70))
        .await?;
    let old = a.get_latest_session_projection(&session).await?.unwrap();
    assert_eq!(
        b.get_latest_session_projection(&session).await?,
        Some(old.clone())
    );
    let winner = command(present(&old), 3, 4, 71);
    let winning_projection = winner.candidate_projection.clone();
    let winning_checkpoint = winner.candidate_checkpoint.clone();
    assert!(matches!(
        a.compare_and_advance_session_frontier(winner).await?,
        FrontierCommitOutcome::Advanced { .. }
    ));
    assert!(matches!(
        b.compare_and_advance_session_frontier(command(present(&old), 3, 6, 72))
            .await?,
        FrontierCommitOutcome::Conflict { .. }
    ));
    let next = command(present(&winning_projection), 5, 6, 73);
    b.set_frontier_fault_for_test(SqliteFrontierFaultPoint::AfterCheckpointInsert);
    assert!(b
        .compare_and_advance_session_frontier(next.clone())
        .await
        .is_err());
    b.set_frontier_fault_for_test(SqliteFrontierFaultPoint::None);
    for body in ["legacy transcript", "{broken", "{}"] {
        let mut invalid = next.clone();
        invalid.candidate_projection.compressed_transcript = body.into();
        invalid.candidate_checkpoint.evidence.output_bytes = body.len();
        assert!(matches!(
            b.compare_and_advance_session_frontier(invalid).await?,
            FrontierCommitOutcome::Rejected { .. }
        ));
    }
    let mut invalid = next.clone();
    invalid.candidate_checkpoint.evidence.output_bytes += 1;
    assert!(matches!(
        b.compare_and_advance_session_frontier(invalid).await?,
        FrontierCommitOutcome::Rejected { .. }
    ));
    drop(a);
    drop(b);
    let reopened = SqliteRuntimeStateStore::connect(&url).await?;
    let reopened_projection = reopened
        .get_latest_session_projection(&session)
        .await?
        .unwrap();
    let reopened_checkpoint = reopened
        .get_frontier_checkpoint_by_projection_id(&winning_projection.projection_id)
        .await?
        .unwrap();
    assert_eq!(reopened_projection, winning_projection);
    assert_eq!(reopened_checkpoint, winning_checkpoint);
    assert_eq!(projection_and_checkpoint_counts(&url).await?, (1, 2));
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query(
        "UPDATE compaction_checkpoints SET source_sequence_start = 4 WHERE source_sequence_end = 4",
    )
    .execute(&pool)
    .await?;
    assert!(reopened
        .compare_and_advance_session_frontier(next.clone())
        .await
        .is_err());
    sqlx::query("UPDATE compaction_checkpoints SET source_sequence_start = 3, output_bytes = output_bytes + 1 WHERE source_sequence_end = 4").execute(&pool).await?;
    assert!(reopened
        .compare_and_advance_session_frontier(next)
        .await
        .is_err());
    assert_eq!(projection_and_checkpoint_counts(&url).await?, (1, 2));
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
            compressed_transcript: encoded.clone(),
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
                input_bytes: 4096,
                output_bytes: encoded.len(),
                input_units: 1024,
                output_units: encoded.len().div_ceil(4),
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

#[tokio::test]
async fn previous_v1_constraints_reload_but_same_length_substitutions_fail() -> Result<()> {
    use sha2::{Digest, Sha256};
    use zen_agent_domain::{FrontierFact, FrontierProjectionPayloadV1, SourceSequenceRange};
    let (store, url) = seeded_store("older-v1").await?;
    let mut first = command(
        ExpectedFrontier::Absent {
            session_id: fixed_session_id(),
            workspace_id: "workspace-m3".to_owned(),
        },
        1,
        4,
        89,
    );
    let mut payload: FrontierProjectionPayloadV1 =
        serde_json::from_str(&first.candidate_projection.compressed_transcript)?;
    let value = "prior rule";
    payload.summary.constraints.push(FrontierFact {
        stable_key: format!(
            "quoted.constraints.userpromptsubmitted.{:x}",
            Sha256::digest(value.as_bytes())
        ),
        value: value.into(),
        source_range: SourceSequenceRange::new(2, 2)?,
    });
    let body = serde_json::to_string(&payload)?;
    first.candidate_checkpoint.evidence.output_bytes = body.len();
    first.candidate_checkpoint.evidence.output_units = body.len().div_ceil(4);
    first.candidate_projection.compressed_transcript = body;
    assert!(matches!(
        store.compare_and_advance_session_frontier(first).await?,
        FrontierCommitOutcome::Advanced { .. }
    ));
    drop(store);
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    let mut row = store
        .get_latest_session_projection(&fixed_session_id())
        .await?
        .unwrap();
    let checkpoint = store
        .get_frontier_checkpoint_by_projection_id(&row.projection_id)
        .await?
        .unwrap();
    FrontierProjectionPayloadV1::validate_checkpoint(&row, &checkpoint)?;
    assert!(FrontierProjectionPayloadV1::decode_record(&row)? == payload);
    row.compressed_transcript = row.compressed_transcript.replace(value, "other rule");
    assert!(FrontierProjectionPayloadV1::decode_record(&row).is_err());
    Ok(())
}

#[tokio::test]
async fn altered_semantic_index_cannot_pass_by_length_alone() -> Result<()> {
    use zen_agent_domain::{FrontierFact, FrontierProjectionPayloadV1, SourceSequenceRange};
    let (store, _) = seeded_store("altered-index").await?;
    let mut first = command(
        ExpectedFrontier::Absent {
            session_id: fixed_session_id(),
            workspace_id: "workspace-m3".to_owned(),
        },
        1,
        4,
        96,
    );
    let mut payload: FrontierProjectionPayloadV1 =
        serde_json::from_str(&first.candidate_projection.compressed_transcript)?;
    payload.summary.goal[0].stable_key = "shareable.goal.primary".into();
    payload.summary.durable_references.push(FrontierFact {
        stable_key: "semantic_fold_summary.v1".into(),
        value: "References [fact:shareable.goal.primary]".into(),
        source_range: SourceSequenceRange::new(1, 4)?,
    });
    let body = serde_json::to_string(&payload)?;
    first.candidate_checkpoint.evidence.output_bytes = body.len();
    first.candidate_checkpoint.evidence.output_units = body.len().div_ceil(4);
    for invalid in [
        body.replace("References", "Fake prose"),
        body.replace("primary]", "unknown]"),
    ] {
        let mut changed = first.clone();
        changed.candidate_projection.compressed_transcript = invalid;
        assert!(matches!(
            store.compare_and_advance_session_frontier(changed).await?,
            FrontierCommitOutcome::Rejected { .. }
        ));
    }
    first.candidate_projection.compressed_transcript = body;
    assert!(matches!(
        store.compare_and_advance_session_frontier(first).await?,
        FrontierCommitOutcome::Advanced { .. }
    ));
    Ok(())
}

fn review_initial() -> FrontierCommitCommand {
    command(
        ExpectedFrontier::Absent {
            session_id: fixed_session_id(),
            workspace_id: "workspace-m3".to_owned(),
        },
        1,
        4,
        90,
    )
}

fn review_next(current: &SessionContextProjectionRecord) -> FrontierCommitCommand {
    let n = current.through_sequence_no;
    command(
        ExpectedFrontier::Present {
            session_id: fixed_session_id(),
            workspace_id: current.workspace_id.clone(),
            projection_id: current.projection_id.clone(),
            through_sequence_no: n,
        },
        n + 1,
        n + 4,
        (100 + n) as u128,
    )
}

async fn review_bad_checkpoint(sql: &str, advance: bool) -> Result<()> {
    let (store, url) = seeded_store("broken-checkpoint").await?;
    let mut command = review_initial();
    for _ in 0..=usize::from(advance) {
        assert!(matches!(
            store
                .compare_and_advance_session_frontier(command.clone())
                .await?,
            FrontierCommitOutcome::Advanced { .. }
        ));
        if advance && command.candidate_projection.through_sequence_no == 4 {
            command = review_next(&command.candidate_projection);
        }
    }
    let pool = sqlx::SqlitePool::connect(&url).await?;
    assert_eq!(sqlx::query(sql).execute(&pool).await?.rows_affected(), 1);
    let current = command.candidate_projection;
    let before = projection_and_checkpoint_counts(&url).await?;
    let result = store
        .get_frontier_checkpoint_by_projection_id(&current.projection_id)
        .await;
    assert!(result.is_err_and(|e| e.is::<zen_agent_ports::UnreadableSessionProjection>()));
    assert!(store
        .compare_and_advance_session_frontier(review_next(&current))
        .await
        .is_err());
    assert_eq!(projection_and_checkpoint_counts(&url).await?, before);
    Ok(())
}

#[tokio::test]
async fn review_atomic_checkpoint_missing_predecessor() -> Result<()> {
    review_bad_checkpoint(
        "DELETE FROM compaction_checkpoints WHERE source_sequence_end=4",
        true,
    )
    .await
}

#[tokio::test]
async fn review_atomic_checkpoint_invalid_start() -> Result<()> {
    review_bad_checkpoint(
        "UPDATE compaction_checkpoints SET source_sequence_start=2",
        false,
    )
    .await
}

#[tokio::test]
async fn review_atomic_checkpoint_dynamic_type() -> Result<()> {
    review_bad_checkpoint(
        "UPDATE compaction_checkpoints SET output_bytes='bad'",
        false,
    )
    .await
}

#[tokio::test]
async fn review_atomic_legacy_upsert_cannot_replace_a_deterministic_winner() -> Result<()> {
    let (store, url) = seeded_store("legacy-conflict").await?;
    let other = SqliteRuntimeStateStore::connect(&url).await?;
    assert!(other
        .get_latest_session_projection(&fixed_session_id())
        .await?
        .is_none());
    let winner = review_initial();
    store
        .compare_and_advance_session_frontier(winner.clone())
        .await?;
    let legacy = SessionContextProjectionRecord::new_for_compression(
        fixed_session_id(),
        "workspace-m3".into(),
        1,
        7,
        4,
        "threshold_exceeded".into(),
        "old transcript".into(),
        fixed_time(7),
    );
    assert!(other
        .upsert_latest_session_projection(legacy)
        .await
        .is_err());
    assert!(
        store
            .get_latest_session_projection(&fixed_session_id())
            .await?
            == Some(winner.candidate_projection)
    );
    assert_eq!(projection_and_checkpoint_counts(&url).await?, (1, 1));
    Ok(())
}

#[tokio::test]
async fn review_atomic_runtime_history_is_bound_to_its_range_and_section() -> Result<()> {
    use zen_agent_domain::{FrontierFact, FrontierProjectionPayloadV1, SourceSequenceRange};
    let (store, _) = seeded_store("history-link").await?;
    for (goal, end) in [(false, 9), (true, 4), (false, 4)] {
        let mut candidate = review_initial();
        let mut payload: FrontierProjectionPayloadV1 =
            serde_json::from_str(&candidate.candidate_projection.compressed_transcript)?;
        payload.summary.goal.clear();
        let section = if goal {
            &mut payload.summary.goal
        } else {
            &mut payload.summary.durable_references
        };
        section.push(FrontierFact {
            stable_key: "runtime_history".into(),
            value: format!("durable events 1..{end}"),
            source_range: SourceSequenceRange::new(1, 4)?,
        });
        let body = serde_json::to_string(&payload)?;
        candidate.candidate_checkpoint.evidence.output_bytes = body.len();
        candidate.candidate_checkpoint.evidence.output_units = body.len().div_ceil(4);
        candidate.candidate_projection.compressed_transcript = body;
        assert_eq!(
            matches!(
                store
                    .compare_and_advance_session_frontier(candidate)
                    .await?,
                FrontierCommitOutcome::Advanced { .. }
            ),
            !goal && end == 4
        );
    }
    Ok(())
}

#[tokio::test]
async fn review_atomic_requires_migrated_prefix_before_commit() -> Result<()> {
    use zen_agent_domain::{FrontierFact, FrontierProjectionPayloadV1, SourceSequenceRange};
    let (store, url) = seeded_store("legacy-prefix").await?;
    let legacy = store
        .upsert_latest_session_projection(SessionContextProjectionRecord::new_for_compression(
            fixed_session_id(),
            "workspace-m3".into(),
            1,
            4,
            4,
            "threshold_exceeded".into(),
            "old transcript".into(),
            fixed_time(4),
        ))
        .await?;
    let mut next = review_next(&legacy);
    assert!(matches!(
        store
            .compare_and_advance_session_frontier(next.clone())
            .await?,
        FrontierCommitOutcome::Rejected { .. }
    ));
    assert_eq!(projection_and_checkpoint_counts(&url).await?, (1, 0));
    let mut payload: FrontierProjectionPayloadV1 =
        serde_json::from_str(&next.candidate_projection.compressed_transcript)?;
    payload.summary.durable_references.push(FrontierFact {
        stable_key: "legacy_projection_baseline".into(),
        value: legacy.compressed_transcript,
        source_range: SourceSequenceRange::new(1, 4)?,
    });
    let with_prefix = |mut command: FrontierCommitCommand| -> Result<FrontierCommitCommand> {
        let mut next_payload: FrontierProjectionPayloadV1 =
            serde_json::from_str(&command.candidate_projection.compressed_transcript)?;
        next_payload
            .summary
            .durable_references
            .clone_from(&payload.summary.durable_references);
        let body = serde_json::to_string(&next_payload)?;
        command.candidate_checkpoint.evidence.output_bytes = body.len();
        command.candidate_checkpoint.evidence.output_units = body.len().div_ceil(4);
        command.candidate_projection.compressed_transcript = body;
        Ok(command)
    };
    next = with_prefix(next)?;
    assert!(matches!(
        store
            .compare_and_advance_session_frontier(next.clone())
            .await?,
        FrontierCommitOutcome::Advanced { .. }
    ));
    let id = &next.candidate_projection.projection_id;
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query("UPDATE compaction_checkpoints SET source_sequence_start=1")
        .execute(&pool)
        .await?;
    let reopened = SqliteRuntimeStateStore::connect(&url).await?;
    let successor = review_next(&next.candidate_projection);
    let valid = with_prefix(successor.clone())?;
    assert!(reopened
        .get_frontier_checkpoint_by_projection_id(id)
        .await
        .is_err());
    assert!(reopened
        .compare_and_advance_session_frontier(valid.clone())
        .await
        .is_err());
    assert_eq!(projection_and_checkpoint_counts(&url).await?, (1, 1));
    sqlx::query("UPDATE compaction_checkpoints SET source_sequence_start=5")
        .execute(&pool)
        .await?;
    assert!(matches!(
        reopened
            .compare_and_advance_session_frontier(successor)
            .await?,
        FrontierCommitOutcome::Rejected { .. }
    ));
    assert!(matches!(
        reopened.compare_and_advance_session_frontier(valid).await?,
        FrontierCommitOutcome::Advanced { .. }
    ));
    // The projection row now holds the successor. Historical checkpoint lookup
    // must still resolve the migration by its original projection ID.
    assert!(
        reopened
            .get_frontier_checkpoint_by_projection_id(id)
            .await?
            == Some(next.candidate_checkpoint)
    );
    let (empty, _) = seeded_store("forged-prefix").await?;
    assert!(matches!(
        empty
            .compare_and_advance_session_frontier(with_prefix(review_initial())?)
            .await?,
        FrontierCommitOutcome::Rejected { .. }
    ));
    Ok(())
}
