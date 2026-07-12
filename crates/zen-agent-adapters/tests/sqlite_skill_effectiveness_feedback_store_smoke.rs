use anyhow::Result;
use sqlx::Row;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    validate_skill_feedback_signal, RecordSkillFeedbackSignalRequest, SkillContextBlock,
    SkillEffectivenessPosture, SkillFeedbackSignalKind, SkillReasonCode, SkillRegistryEntry,
    SkillRegistryEntryId, SkillRegistryEntryState, SkillVersion, SkillVersionEffectiveness,
    SkillVersionId, SkillVersionRolloutState,
};
use zen_agent_ports::{
    SkillEffectivenessFeedbackQuery, SkillEffectivenessFeedbackStorePort, SkillFeedbackApplyStatus,
    SkillRegistryStorePort,
};

#[tokio::test]
async fn schema_creates_four_feedback_tables_without_private_columns() -> Result<()> {
    let db_url = temp_sqlite_database_url("skill-effectiveness-feedback-schema");
    let _store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let pool = sqlx::SqlitePool::connect(&db_url).await?;

    let feedback_tables = sqlx::query(
        r#"
        SELECT name FROM sqlite_master
        WHERE type = 'table' AND name LIKE 'skill_effectiveness_%'
        ORDER BY name
        "#,
    )
    .fetch_all(&pool)
    .await?
    .into_iter()
    .map(|row| row.get::<String, _>("name"))
    .collect::<Vec<_>>();

    assert_eq!(
        feedback_tables,
        vec![
            "skill_effectiveness_aggregates".to_owned(),
            "skill_effectiveness_evidence".to_owned(),
            "skill_effectiveness_idempotency_keys".to_owned(),
            "skill_effectiveness_reason_counts".to_owned(),
        ]
    );

    let mut all_column_names = Vec::new();
    for table in &feedback_tables {
        let pragma = format!("PRAGMA table_info({table})");
        let columns = sqlx::query(&pragma).fetch_all(&pool).await?;
        all_column_names.extend(columns.into_iter().map(|row| row.get::<String, _>("name")));
    }

    assert!(!all_column_names.iter().any(|name| matches!(
        name.as_str(),
        "prompt"
            | "transcript"
            | "assistant_response"
            | "tool_input"
            | "tool_output"
            | "path"
            | "secret"
            | "note"
            | "metadata_json"
    )));
    Ok(())
}

#[tokio::test]
async fn m2_boundary_excludes_payloads_and_external_surfaces() -> Result<()> {
    let adapter_source =
        include_str!("../src/sqlite/skill_effectiveness_feedback_store.rs").to_ascii_lowercase();
    for forbidden in [
        "prompt",
        "transcript",
        "assistant_response",
        "tool_output",
        "metadata_json",
        "payload_json",
        "runtime_event",
        "recommendation",
        "tonic",
        "grpc",
        "governance",
        "disable_skill",
        "rollback_skill",
        "serde_json::value",
        "usage_count",
        "successful_usage_count",
        "failed_usage_count",
        "operator_correction_count",
        "latest_outcome",
        "3000",
        "6000",
    ] {
        assert!(
            !adapter_source.contains(forbidden),
            "forbidden token: {forbidden}"
        );
    }
    assert!(adapter_source.contains("evaluate_skill_effectiveness"));

    let db_url = temp_sqlite_database_url("skill-effectiveness-feedback-boundary");
    let _store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    let rows = sqlx::query(
        "SELECT name, sql FROM sqlite_master WHERE type = 'table' AND name LIKE 'skill_effectiveness_%'",
    )
    .fetch_all(&pool)
    .await?;
    for row in rows {
        let sql = row.get::<String, _>("sql").to_ascii_lowercase();
        for forbidden in [
            "prompt",
            "transcript",
            "assistant_response",
            "tool_output",
            "metadata_json",
            "payload_json",
            "input_json",
            "output_json",
            "content_json",
            "secret",
            "note",
            "path",
        ] {
            assert!(
                !sql.contains(forbidden),
                "forbidden schema token: {forbidden}"
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn schema_reapplication_preserves_legacy_skill_version_effectiveness() -> Result<()> {
    let db_url = temp_sqlite_database_url("skill-effectiveness-feedback-legacy");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let now = OffsetDateTime::now_utc();
    let entry_id = SkillRegistryEntryId(Uuid::new_v4());
    let version_id = SkillVersionId(Uuid::new_v4());
    let expected_effectiveness = SkillVersionEffectiveness {
        usage_count: 9,
        successful_usage_count: 5,
        failed_usage_count: 3,
        operator_correction_count: 1,
        latest_outcome: Some("operator-reviewed".to_owned()),
    };

    store
        .upsert_skill_registry_entry(SkillRegistryEntry {
            skill_registry_entry_id: entry_id.clone(),
            stable_name: "skill.feedback.legacy-preservation".to_owned(),
            display_name: "Legacy preservation".to_owned(),
            description: "Preserves legacy effectiveness counters.".to_owned(),
            state: SkillRegistryEntryState::Active,
            active_version_id: None,
            source_candidate_id: None,
            created_at: now,
            updated_at: now,
        })
        .await?;
    store
        .create_skill_version(SkillVersion {
            skill_version_id: version_id.clone(),
            skill_registry_entry_id: entry_id,
            version: 1,
            source_candidate_id: None,
            content_hash: "sha256:legacy-preservation-v1".to_owned(),
            context_blocks: vec![SkillContextBlock::new(
                "Legacy",
                "Keep lifecycle effectiveness data unchanged.",
            )],
            rollout_state: SkillVersionRolloutState::Inactive,
            rollback_target_version_id: None,
            operator_note: "legacy effectiveness seed".to_owned(),
            filesystem_provenance: None,
            effectiveness: expected_effectiveness.clone(),
            created_at: now,
            updated_at: now,
        })
        .await?;
    drop(store);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let loaded = reopened
        .get_skill_version(&version_id)
        .await?
        .expect("seeded skill version");
    assert_eq!(loaded.effectiveness, expected_effectiveness);
    Ok(())
}

#[tokio::test]
async fn apply_known_version_operator_helpful_updates_stable_and_version_scope() -> Result<()> {
    let db_url = temp_sqlite_database_url("skill-effectiveness-feedback-known-version");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let generated_at = OffsetDateTime::parse(
        "2026-07-12T09:00:00Z",
        &time::format_description::well_known::Rfc3339,
    )?;

    let result = store
        .apply_skill_feedback_signal(feedback_signal(
            SkillFeedbackSignalKind::OperatorHelpful,
            Some("version-1"),
            None,
            "known-version-helpful-1",
        )?)
        .await?;

    assert_eq!(result.status, SkillFeedbackApplyStatus::Applied);
    assert_eq!(result.stable_snapshot.lifecycle_version_id, None);
    assert_eq!(result.stable_snapshot.helpful_count, 1);
    assert_eq!(result.stable_snapshot.sample_count, 1);

    let version_snapshot = result.version_snapshot.expect("version snapshot");
    assert_eq!(
        version_snapshot.lifecycle_version_id.as_deref(),
        Some("version-1")
    );
    assert_eq!(version_snapshot.helpful_count, 1);
    assert_eq!(version_snapshot.sample_count, 1);
    assert_eq!(version_snapshot.unhelpful_count, 0);

    let stable_read = store
        .get_skill_effectiveness_feedback(SkillEffectivenessFeedbackQuery {
            workspace_id: "workspace.main".to_owned(),
            stable_skill_name: "skill.rust-review".to_owned(),
            lifecycle_version_id: None,
            generated_at,
        })
        .await?
        .expect("stable snapshot");
    let version_read = store
        .get_skill_effectiveness_feedback(SkillEffectivenessFeedbackQuery {
            workspace_id: "workspace.main".to_owned(),
            stable_skill_name: "skill.rust-review".to_owned(),
            lifecycle_version_id: Some("version-1".to_owned()),
            generated_at,
        })
        .await?
        .expect("version snapshot");
    assert_eq!(stable_read.helpful_count, 1);
    assert_eq!(version_read.helpful_count, 1);
    assert_eq!(stable_read.generated_at, generated_at);
    Ok(())
}

#[tokio::test]
async fn apply_all_signal_kinds_to_expected_counters_and_skip_reason() -> Result<()> {
    let db_url = temp_sqlite_database_url("skill-effectiveness-feedback-counters");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let cases = [
        (SkillFeedbackSignalKind::Recommended, None),
        (SkillFeedbackSignalKind::Selected, None),
        (SkillFeedbackSignalKind::Attached, None),
        (
            SkillFeedbackSignalKind::Skipped,
            Some(SkillReasonCode::SetupRequired),
        ),
        (SkillFeedbackSignalKind::TaskSucceeded, None),
        (SkillFeedbackSignalKind::TaskFailed, None),
        (SkillFeedbackSignalKind::OperatorHelpful, None),
        (SkillFeedbackSignalKind::OperatorUnhelpful, None),
        (SkillFeedbackSignalKind::OperatorNeedsReview, None),
    ];

    for (index, (kind, reason)) in cases.into_iter().enumerate() {
        store
            .apply_skill_feedback_signal(feedback_signal(
                kind,
                None,
                reason,
                &format!("mapping-{index}"),
            )?)
            .await?;
    }

    let snapshot = store
        .get_skill_effectiveness_feedback(SkillEffectivenessFeedbackQuery {
            workspace_id: "workspace.main".to_owned(),
            stable_skill_name: "skill.rust-review".to_owned(),
            lifecycle_version_id: None,
            generated_at: OffsetDateTime::UNIX_EPOCH,
        })
        .await?
        .expect("stable snapshot");

    assert_eq!(snapshot.recommended_count, 1);
    assert_eq!(snapshot.selected_count, 1);
    assert_eq!(snapshot.attached_count, 1);
    assert_eq!(snapshot.succeeded_outcome_count, 1);
    assert_eq!(snapshot.failed_outcome_count, 1);
    assert_eq!(snapshot.helpful_count, 1);
    assert_eq!(snapshot.unhelpful_count, 1);
    assert_eq!(snapshot.needs_review_count, 1);
    assert_eq!(snapshot.sample_count, 5);
    assert_eq!(snapshot.skipped_reason_histogram.len(), 1);
    assert_eq!(
        snapshot.skipped_reason_histogram[0].reason_code,
        SkillReasonCode::SetupRequired
    );
    assert_eq!(snapshot.skipped_reason_histogram[0].count, 1);
    Ok(())
}

#[tokio::test]
async fn apply_stable_only_signal_has_no_version_snapshot_and_absent_read_is_none() -> Result<()> {
    let db_url = temp_sqlite_database_url("skill-effectiveness-feedback-stable-only");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    assert!(store
        .get_skill_effectiveness_feedback(SkillEffectivenessFeedbackQuery {
            workspace_id: "workspace.main".to_owned(),
            stable_skill_name: "skill.missing".to_owned(),
            lifecycle_version_id: None,
            generated_at: OffsetDateTime::UNIX_EPOCH,
        })
        .await?
        .is_none());

    let result = store
        .apply_skill_feedback_signal(feedback_signal(
            SkillFeedbackSignalKind::TaskSucceeded,
            None,
            None,
            "stable-only-succeeded-1",
        )?)
        .await?;

    assert_eq!(result.status, SkillFeedbackApplyStatus::Applied);
    assert!(result.version_snapshot.is_none());
    assert_eq!(result.stable_snapshot.succeeded_outcome_count, 1);
    assert_eq!(result.stable_snapshot.failed_outcome_count, 0);
    Ok(())
}

#[tokio::test]
async fn bounded_evidence_retains_latest_twenty_per_polarity() -> Result<()> {
    let db_url = temp_sqlite_database_url("skill-effectiveness-feedback-evidence-bound");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;

    for index in 0..21 {
        store
            .apply_skill_feedback_signal(feedback_signal_at(
                SkillFeedbackSignalKind::OperatorHelpful,
                None,
                None,
                &format!("positive-{index}"),
                &format!("2026-07-12T08:{index:02}:00Z"),
                &format!("session-pos-{index}"),
                &format!("task-pos-{index}"),
            )?)
            .await?;
        store
            .apply_skill_feedback_signal(feedback_signal_at(
                SkillFeedbackSignalKind::OperatorUnhelpful,
                None,
                None,
                &format!("negative-{index}"),
                &format!("2026-07-12T09:{index:02}:00Z"),
                &format!("session-neg-{index}"),
                &format!("task-neg-{index}"),
            )?)
            .await?;
    }

    let snapshot = store
        .get_skill_effectiveness_feedback(SkillEffectivenessFeedbackQuery {
            workspace_id: "workspace.main".to_owned(),
            stable_skill_name: "skill.rust-review".to_owned(),
            lifecycle_version_id: None,
            generated_at: OffsetDateTime::UNIX_EPOCH,
        })
        .await?
        .expect("stable snapshot");

    assert_eq!(snapshot.latest_positive_evidence.len(), 20);
    assert_eq!(snapshot.latest_negative_evidence.len(), 20);
    assert_eq!(
        snapshot.latest_positive_evidence[0].task_id.as_deref(),
        Some("task-pos-20")
    );
    assert_eq!(
        snapshot.latest_negative_evidence[0].task_id.as_deref(),
        Some("task-neg-20")
    );

    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    assert_eq!(evidence_row_count(&pool, "POSITIVE").await?, 20);
    assert_eq!(evidence_row_count(&pool, "NEGATIVE").await?, 20);
    Ok(())
}

#[tokio::test]
async fn bounded_unknown_skip_reasons_overflow_into_other_bucket() -> Result<()> {
    let db_url = temp_sqlite_database_url("skill-effectiveness-feedback-reason-bound");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;

    for index in 0..33 {
        store
            .apply_skill_feedback_signal(feedback_signal(
                SkillFeedbackSignalKind::Skipped,
                None,
                Some(SkillReasonCode::Unknown(format!(
                    "skill.feedback.reason.unknown-{index}"
                ))),
                &format!("unknown-reason-{index}"),
            )?)
            .await?;
    }

    let snapshot = store
        .get_skill_effectiveness_feedback(SkillEffectivenessFeedbackQuery {
            workspace_id: "workspace.main".to_owned(),
            stable_skill_name: "skill.rust-review".to_owned(),
            lifecycle_version_id: None,
            generated_at: OffsetDateTime::UNIX_EPOCH,
        })
        .await?
        .expect("stable snapshot");

    assert_eq!(snapshot.skipped_reason_histogram.len(), 32);
    assert!(snapshot.skipped_reason_histogram.iter().any(|bucket| {
        bucket.reason_code == SkillReasonCode::Unknown("skill.feedback.reason.other".to_owned())
    }));

    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    let reason_rows: i64 = sqlx::query(
        r#"
        SELECT COUNT(*) AS count
        FROM skill_effectiveness_reason_counts
        WHERE workspace_id = 'workspace.main'
          AND stable_skill_name = 'skill.rust-review'
          AND lifecycle_version_id = ''
        "#,
    )
    .fetch_one(&pool)
    .await?
    .get("count");
    assert_eq!(reason_rows, 32);
    Ok(())
}

#[tokio::test]
async fn bounded_replay_window_keeps_recent_1024_and_allows_evicted_replay() -> Result<()> {
    let db_url = temp_sqlite_database_url("skill-effectiveness-feedback-replay-bound");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;

    for index in 0..1025 {
        store
            .apply_skill_feedback_signal(feedback_signal(
                SkillFeedbackSignalKind::Selected,
                None,
                None,
                &format!("replay-{index}"),
            )?)
            .await?;
    }

    let duplicate = store
        .apply_skill_feedback_signal(feedback_signal(
            SkillFeedbackSignalKind::Selected,
            None,
            None,
            "replay-1024",
        )?)
        .await?;
    assert_eq!(duplicate.status, SkillFeedbackApplyStatus::Duplicate);

    let evicted_replay = store
        .apply_skill_feedback_signal(feedback_signal(
            SkillFeedbackSignalKind::Selected,
            None,
            None,
            "replay-0",
        )?)
        .await?;
    assert_eq!(evicted_replay.status, SkillFeedbackApplyStatus::Applied);
    assert_eq!(evicted_replay.stable_snapshot.selected_count, 1026);

    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    let ledger_rows: i64 = sqlx::query(
        r#"
        SELECT COUNT(*) AS count
        FROM skill_effectiveness_idempotency_keys
        WHERE workspace_id = 'workspace.main' AND stable_skill_name = 'skill.rust-review'
        "#,
    )
    .fetch_one(&pool)
    .await?
    .get("count");
    assert_eq!(ledger_rows, 1024);
    Ok(())
}

#[tokio::test]
async fn snapshot_five_helpful_samples_use_m1_healthy_evaluation() -> Result<()> {
    let db_url = temp_sqlite_database_url("skill-effectiveness-feedback-snapshot-healthy");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;

    for index in 0..5 {
        store
            .apply_skill_feedback_signal(feedback_signal(
                SkillFeedbackSignalKind::OperatorHelpful,
                None,
                None,
                &format!("healthy-{index}"),
            )?)
            .await?;
    }

    let snapshot = store
        .get_skill_effectiveness_feedback(SkillEffectivenessFeedbackQuery {
            workspace_id: "workspace.main".to_owned(),
            stable_skill_name: "skill.rust-review".to_owned(),
            lifecycle_version_id: None,
            generated_at: OffsetDateTime::UNIX_EPOCH,
        })
        .await?
        .expect("healthy snapshot");

    assert_eq!(snapshot.helpful_count, 5);
    assert_eq!(snapshot.sample_count, 5);
    assert_eq!(snapshot.posture, SkillEffectivenessPosture::Healthy);
    assert!(snapshot
        .reason_codes
        .contains(&SkillReasonCode::EffectivenessHealthy));
    Ok(())
}

#[tokio::test]
async fn snapshot_repeated_setup_and_blocked_skips_feed_m1_guidance() -> Result<()> {
    let db_url = temp_sqlite_database_url("skill-effectiveness-feedback-snapshot-skips");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;

    for index in 0..2 {
        store
            .apply_skill_feedback_signal(feedback_signal(
                SkillFeedbackSignalKind::Skipped,
                None,
                Some(SkillReasonCode::SetupRequired),
                &format!("setup-skip-{index}"),
            )?)
            .await?;
        store
            .apply_skill_feedback_signal(feedback_signal(
                SkillFeedbackSignalKind::Skipped,
                None,
                Some(SkillReasonCode::ScanBlocked),
                &format!("blocked-skip-{index}"),
            )?)
            .await?;
    }

    let snapshot = store
        .get_skill_effectiveness_feedback(SkillEffectivenessFeedbackQuery {
            workspace_id: "workspace.main".to_owned(),
            stable_skill_name: "skill.rust-review".to_owned(),
            lifecycle_version_id: None,
            generated_at: OffsetDateTime::UNIX_EPOCH,
        })
        .await?
        .expect("skip snapshot");

    assert_eq!(snapshot.sample_count, 0);
    assert_eq!(snapshot.skipped_reason_histogram.len(), 2);
    assert!(snapshot
        .reason_codes
        .contains(&SkillReasonCode::EffectivenessRepeatedSkip));
    Ok(())
}

#[tokio::test]
async fn snapshot_reopen_preserves_counters_reasons_and_evidence() -> Result<()> {
    let db_url = temp_sqlite_database_url("skill-effectiveness-feedback-snapshot-reopen");
    let generated_at = OffsetDateTime::parse(
        "2026-07-12T10:00:00Z",
        &time::format_description::well_known::Rfc3339,
    )?;
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    store
        .apply_skill_feedback_signal(feedback_signal(
            SkillFeedbackSignalKind::TaskSucceeded,
            Some("version-1"),
            None,
            "restart-positive",
        )?)
        .await?;
    store
        .apply_skill_feedback_signal(feedback_signal(
            SkillFeedbackSignalKind::Skipped,
            Some("version-1"),
            Some(SkillReasonCode::SetupRequired),
            "restart-skip",
        )?)
        .await?;
    store
        .apply_skill_feedback_signal(feedback_signal(
            SkillFeedbackSignalKind::OperatorUnhelpful,
            Some("version-1"),
            None,
            "restart-negative",
        )?)
        .await?;

    let before = store
        .get_skill_effectiveness_feedback(SkillEffectivenessFeedbackQuery {
            workspace_id: "workspace.main".to_owned(),
            stable_skill_name: "skill.rust-review".to_owned(),
            lifecycle_version_id: Some("version-1".to_owned()),
            generated_at,
        })
        .await?
        .expect("version snapshot before reopen");
    drop(store);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let after = reopened
        .get_skill_effectiveness_feedback(SkillEffectivenessFeedbackQuery {
            workspace_id: "workspace.main".to_owned(),
            stable_skill_name: "skill.rust-review".to_owned(),
            lifecycle_version_id: Some("version-1".to_owned()),
            generated_at,
        })
        .await?
        .expect("version snapshot after reopen");

    assert_eq!(after, before);
    assert_eq!(after.latest_positive_evidence.len(), 1);
    assert_eq!(after.latest_negative_evidence.len(), 1);
    assert_eq!(after.skipped_reason_histogram.len(), 1);
    Ok(())
}

#[tokio::test]
async fn snapshot_concurrent_unique_writes_count_once_each() -> Result<()> {
    let db_url = temp_sqlite_database_url("skill-effectiveness-feedback-concurrent-unique");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let mut tasks = Vec::new();
    for index in 0..32 {
        let worker = store.clone();
        tasks.push(tokio::spawn(async move {
            let result = worker
                .apply_skill_feedback_signal(feedback_signal(
                    SkillFeedbackSignalKind::OperatorHelpful,
                    None,
                    None,
                    &format!("concurrent-unique-{index}"),
                )?)
                .await?;
            Ok::<_, anyhow::Error>(result.status)
        }));
    }

    let mut applied = 0;
    for task in tasks {
        if task.await?? == SkillFeedbackApplyStatus::Applied {
            applied += 1;
        }
    }
    assert_eq!(applied, 32);

    let snapshot = store
        .get_skill_effectiveness_feedback(SkillEffectivenessFeedbackQuery {
            workspace_id: "workspace.main".to_owned(),
            stable_skill_name: "skill.rust-review".to_owned(),
            lifecycle_version_id: None,
            generated_at: OffsetDateTime::UNIX_EPOCH,
        })
        .await?
        .expect("concurrent unique snapshot");
    assert_eq!(snapshot.helpful_count, 32);
    assert_eq!(snapshot.sample_count, 32);
    Ok(())
}

#[tokio::test]
async fn snapshot_concurrent_duplicate_writes_apply_once() -> Result<()> {
    let db_url = temp_sqlite_database_url("skill-effectiveness-feedback-concurrent-duplicate");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let mut tasks = Vec::new();
    for _ in 0..32 {
        let worker = store.clone();
        tasks.push(tokio::spawn(async move {
            let result = worker
                .apply_skill_feedback_signal(feedback_signal(
                    SkillFeedbackSignalKind::OperatorHelpful,
                    None,
                    None,
                    "concurrent-duplicate",
                )?)
                .await?;
            Ok::<_, anyhow::Error>(result.status)
        }));
    }

    let mut applied = 0;
    let mut duplicates = 0;
    for task in tasks {
        match task.await?? {
            SkillFeedbackApplyStatus::Applied => applied += 1,
            SkillFeedbackApplyStatus::Duplicate => duplicates += 1,
        }
    }
    assert_eq!(applied, 1);
    assert_eq!(duplicates, 31);

    let snapshot = store
        .get_skill_effectiveness_feedback(SkillEffectivenessFeedbackQuery {
            workspace_id: "workspace.main".to_owned(),
            stable_skill_name: "skill.rust-review".to_owned(),
            lifecycle_version_id: None,
            generated_at: OffsetDateTime::UNIX_EPOCH,
        })
        .await?
        .expect("concurrent duplicate snapshot");
    assert_eq!(snapshot.helpful_count, 1);
    assert_eq!(snapshot.sample_count, 1);
    Ok(())
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}

fn feedback_signal(
    signal_kind: SkillFeedbackSignalKind,
    lifecycle_version_id: Option<&str>,
    reason_code: Option<SkillReasonCode>,
    idempotency_key: &str,
) -> Result<zen_agent_domain::ValidatedSkillFeedbackSignal> {
    feedback_signal_at(
        signal_kind,
        lifecycle_version_id,
        reason_code,
        idempotency_key,
        "2026-07-12T08:00:00Z",
        "session-1",
        "task-1",
    )
}

fn feedback_signal_at(
    signal_kind: SkillFeedbackSignalKind,
    lifecycle_version_id: Option<&str>,
    reason_code: Option<SkillReasonCode>,
    idempotency_key: &str,
    occurred_at: &str,
    session_id: &str,
    task_id: &str,
) -> Result<zen_agent_domain::ValidatedSkillFeedbackSignal> {
    validate_skill_feedback_signal(RecordSkillFeedbackSignalRequest {
        workspace_id: " Workspace.Main ".to_owned(),
        stable_skill_name: " Skill.Rust-Review ".to_owned(),
        lifecycle_version_id: lifecycle_version_id.map(str::to_owned),
        session_id: Some(session_id.to_owned()),
        task_id: Some(task_id.to_owned()),
        signal_kind,
        reason_code,
        occurred_at: occurred_at.to_owned(),
        idempotency_key: format!("feedback:{idempotency_key}"),
    })
    .map_err(|error| anyhow::anyhow!("{error:?}"))
}

async fn evidence_row_count(pool: &sqlx::SqlitePool, polarity: &str) -> Result<i64> {
    Ok(sqlx::query(
        r#"
        SELECT COUNT(*) AS count
        FROM skill_effectiveness_evidence
        WHERE workspace_id = 'workspace.main'
          AND stable_skill_name = 'skill.rust-review'
          AND lifecycle_version_id = ''
          AND polarity = ?1
        "#,
    )
    .bind(polarity)
    .fetch_one(pool)
    .await?
    .get("count"))
}
