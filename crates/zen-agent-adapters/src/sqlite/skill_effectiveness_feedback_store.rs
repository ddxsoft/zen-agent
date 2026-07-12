use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sqlx::sqlite::SqliteRow;
use sqlx::Row;
use zen_agent_domain::{
    evaluate_skill_effectiveness, SkillEffectivenessEvaluationInput,
    SkillEffectivenessFeedbackSnapshot, SkillEffectivenessSnapshotInput, SkillFeedbackEvidence,
    SkillFeedbackReasonCount, SkillFeedbackSignalKind, SkillReasonCode,
    ValidatedSkillFeedbackSignal, MAX_SKILL_FEEDBACK_NEGATIVE_EVIDENCE,
    MAX_SKILL_FEEDBACK_POSITIVE_EVIDENCE, MAX_SKILL_FEEDBACK_REASON_HISTOGRAM,
};
use zen_agent_ports::{
    ApplySkillFeedbackSignalResult, SkillEffectivenessFeedbackQuery,
    SkillEffectivenessFeedbackStorePort, SkillFeedbackApplyStatus,
    SKILL_FEEDBACK_IDEMPOTENCY_WINDOW,
};

use super::session_store::{format_timestamp, parse_timestamp};
use super::SqliteRuntimeStateStore;

const STABLE_SCOPE_VERSION_ID: &str = "";
const OTHER_REASON_CODE: &str = "skill.feedback.reason.other";
const SQLITE_COUNTER_MAX: i64 = i64::MAX;

#[async_trait]
impl SkillEffectivenessFeedbackStorePort for SqliteRuntimeStateStore {
    async fn apply_skill_feedback_signal(
        &self,
        signal: ValidatedSkillFeedbackSignal,
    ) -> Result<ApplySkillFeedbackSignalResult> {
        let mut tx = self.pool.begin().await?;
        let occurred_at = format_timestamp(signal.occurred_at())?;
        let inserted = sqlx::query(
            r#"
            INSERT INTO skill_effectiveness_idempotency_keys (
                workspace_id, stable_skill_name, idempotency_key, accepted_at
            )
            VALUES (?1, ?2, ?3, ?4)
            ON CONFLICT(workspace_id, stable_skill_name, idempotency_key) DO NOTHING
            "#,
        )
        .bind(signal.workspace_id())
        .bind(signal.stable_skill_name())
        .bind(signal.idempotency_key())
        .bind(&occurred_at)
        .execute(&mut *tx)
        .await?;

        if inserted.rows_affected() == 0 {
            let stable_snapshot = load_snapshot_in_tx(
                &mut tx,
                signal.workspace_id(),
                signal.stable_skill_name(),
                STABLE_SCOPE_VERSION_ID,
                signal.occurred_at(),
            )
            .await?
            .ok_or_else(|| anyhow!("duplicate feedback key has no stable aggregate"))?;
            let version_snapshot = if let Some(version_id) = signal.lifecycle_version_id() {
                load_snapshot_in_tx(
                    &mut tx,
                    signal.workspace_id(),
                    signal.stable_skill_name(),
                    version_id,
                    signal.occurred_at(),
                )
                .await?
            } else {
                None
            };
            tx.commit().await?;
            return Ok(ApplySkillFeedbackSignalResult {
                status: SkillFeedbackApplyStatus::Duplicate,
                stable_snapshot,
                version_snapshot,
            });
        }

        apply_signal_to_scope(&mut tx, &signal, STABLE_SCOPE_VERSION_ID).await?;
        if let Some(version_id) = signal.lifecycle_version_id() {
            apply_signal_to_scope(&mut tx, &signal, version_id).await?;
        }
        trim_idempotency_keys(&mut tx, &signal).await?;

        let stable_snapshot = load_snapshot_in_tx(
            &mut tx,
            signal.workspace_id(),
            signal.stable_skill_name(),
            STABLE_SCOPE_VERSION_ID,
            signal.occurred_at(),
        )
        .await?
        .ok_or_else(|| anyhow!("stable aggregate missing after feedback apply"))?;
        let version_snapshot = if let Some(version_id) = signal.lifecycle_version_id() {
            load_snapshot_in_tx(
                &mut tx,
                signal.workspace_id(),
                signal.stable_skill_name(),
                version_id,
                signal.occurred_at(),
            )
            .await?
        } else {
            None
        };
        tx.commit().await?;

        Ok(ApplySkillFeedbackSignalResult {
            status: SkillFeedbackApplyStatus::Applied,
            stable_snapshot,
            version_snapshot,
        })
    }

    async fn get_skill_effectiveness_feedback(
        &self,
        query: SkillEffectivenessFeedbackQuery,
    ) -> Result<Option<SkillEffectivenessFeedbackSnapshot>> {
        let lifecycle_version_id = query.lifecycle_version_id.as_deref().unwrap_or_default();
        load_snapshot_from_pool(
            &self.pool,
            &query.workspace_id,
            &query.stable_skill_name,
            lifecycle_version_id,
            query.generated_at,
        )
        .await
    }
}

async fn apply_signal_to_scope(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    signal: &ValidatedSkillFeedbackSignal,
    lifecycle_version_id: &str,
) -> Result<()> {
    let occurred_at = format_timestamp(signal.occurred_at())?;
    ensure_aggregate(tx, signal, lifecycle_version_id, &occurred_at).await?;

    if let Some(counter_column) = counter_column_for_signal(signal.signal_kind()) {
        let sql = format!(
            "UPDATE skill_effectiveness_aggregates \
             SET {counter_column} = {counter_column} + 1, updated_at = ?4 \
             WHERE workspace_id = ?1 \
               AND stable_skill_name = ?2 \
               AND lifecycle_version_id = ?3 \
               AND {counter_column} < ?5"
        );
        let updated = sqlx::query(&sql)
            .bind(signal.workspace_id())
            .bind(signal.stable_skill_name())
            .bind(lifecycle_version_id)
            .bind(&occurred_at)
            .bind(SQLITE_COUNTER_MAX)
            .execute(&mut **tx)
            .await?;
        if updated.rows_affected() != 1 {
            return Err(anyhow!("skill feedback counter overflow"));
        }
    }

    if signal.signal_kind() == &SkillFeedbackSignalKind::Skipped {
        increment_reason_bucket(tx, signal, lifecycle_version_id).await?;
    }
    if let Some(polarity) = evidence_polarity(signal.signal_kind()) {
        insert_evidence_and_trim(tx, signal, lifecycle_version_id, polarity).await?;
    }

    Ok(())
}

async fn ensure_aggregate(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    signal: &ValidatedSkillFeedbackSignal,
    lifecycle_version_id: &str,
    updated_at: &str,
) -> Result<()> {
    sqlx::query(
        r#"
        INSERT INTO skill_effectiveness_aggregates (
            workspace_id, stable_skill_name, lifecycle_version_id, updated_at
        )
        VALUES (?1, ?2, ?3, ?4)
        ON CONFLICT(workspace_id, stable_skill_name, lifecycle_version_id)
        DO UPDATE SET updated_at = excluded.updated_at
        "#,
    )
    .bind(signal.workspace_id())
    .bind(signal.stable_skill_name())
    .bind(lifecycle_version_id)
    .bind(updated_at)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn increment_reason_bucket(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    signal: &ValidatedSkillFeedbackSignal,
    lifecycle_version_id: &str,
) -> Result<()> {
    let reason_code = persisted_reason_code(tx, signal, lifecycle_version_id).await?;
    let inserted = sqlx::query(
        r#"
        INSERT INTO skill_effectiveness_reason_counts (
            workspace_id, stable_skill_name, lifecycle_version_id, reason_code, count
        )
        VALUES (?1, ?2, ?3, ?4, 1)
        ON CONFLICT(workspace_id, stable_skill_name, lifecycle_version_id, reason_code) DO NOTHING
        "#,
    )
    .bind(signal.workspace_id())
    .bind(signal.stable_skill_name())
    .bind(lifecycle_version_id)
    .bind(&reason_code)
    .execute(&mut **tx)
    .await?;
    if inserted.rows_affected() == 1 {
        return Ok(());
    }

    let updated = sqlx::query(
        r#"
        UPDATE skill_effectiveness_reason_counts
        SET count = count + 1
        WHERE workspace_id = ?1
          AND stable_skill_name = ?2
          AND lifecycle_version_id = ?3
          AND reason_code = ?4
          AND count < ?5
        "#,
    )
    .bind(signal.workspace_id())
    .bind(signal.stable_skill_name())
    .bind(lifecycle_version_id)
    .bind(&reason_code)
    .bind(SQLITE_COUNTER_MAX)
    .execute(&mut **tx)
    .await?;
    if updated.rows_affected() != 1 {
        return Err(anyhow!("skill feedback reason counter overflow"));
    }
    Ok(())
}

async fn persisted_reason_code(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    signal: &ValidatedSkillFeedbackSignal,
    lifecycle_version_id: &str,
) -> Result<String> {
    let reason_code = signal
        .reason_code()
        .ok_or_else(|| anyhow!("validated skipped feedback missing reason"))?;
    let reason_code_value = reason_code.as_str();
    if !matches!(reason_code, SkillReasonCode::Unknown(_)) || reason_code_value == OTHER_REASON_CODE
    {
        return Ok(reason_code_value.to_owned());
    }

    let exact_count: i64 = sqlx::query(
        r#"
        SELECT COUNT(*) AS count
        FROM skill_effectiveness_reason_counts
        WHERE workspace_id = ?1
          AND stable_skill_name = ?2
          AND lifecycle_version_id = ?3
          AND reason_code = ?4
        "#,
    )
    .bind(signal.workspace_id())
    .bind(signal.stable_skill_name())
    .bind(lifecycle_version_id)
    .bind(reason_code_value)
    .fetch_one(&mut **tx)
    .await?
    .get("count");
    if exact_count > 0 {
        return Ok(reason_code_value.to_owned());
    }

    let other_count: i64 = sqlx::query(
        r#"
        SELECT COUNT(*) AS count
        FROM skill_effectiveness_reason_counts
        WHERE workspace_id = ?1
          AND stable_skill_name = ?2
          AND lifecycle_version_id = ?3
          AND reason_code = ?4
        "#,
    )
    .bind(signal.workspace_id())
    .bind(signal.stable_skill_name())
    .bind(lifecycle_version_id)
    .bind(OTHER_REASON_CODE)
    .fetch_one(&mut **tx)
    .await?
    .get("count");
    if other_count > 0 {
        return Ok(OTHER_REASON_CODE.to_owned());
    }

    let bucket_count: i64 = sqlx::query(
        r#"
        SELECT COUNT(*) AS count
        FROM skill_effectiveness_reason_counts
        WHERE workspace_id = ?1
          AND stable_skill_name = ?2
          AND lifecycle_version_id = ?3
        "#,
    )
    .bind(signal.workspace_id())
    .bind(signal.stable_skill_name())
    .bind(lifecycle_version_id)
    .fetch_one(&mut **tx)
    .await?
    .get("count");
    if bucket_count >= (MAX_SKILL_FEEDBACK_REASON_HISTOGRAM as i64 - 1) {
        return Ok(OTHER_REASON_CODE.to_owned());
    }

    Ok(reason_code_value.to_owned())
}

async fn insert_evidence_and_trim(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    signal: &ValidatedSkillFeedbackSignal,
    lifecycle_version_id: &str,
    polarity: &str,
) -> Result<()> {
    let occurred_at = format_timestamp(signal.occurred_at())?;
    sqlx::query(
        r#"
        INSERT INTO skill_effectiveness_evidence (
            workspace_id, stable_skill_name, lifecycle_version_id, polarity, occurred_at,
            signal_kind, reason_code, session_id, task_id
        )
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
        "#,
    )
    .bind(signal.workspace_id())
    .bind(signal.stable_skill_name())
    .bind(lifecycle_version_id)
    .bind(polarity)
    .bind(&occurred_at)
    .bind(signal.signal_kind().as_str())
    .bind(signal.reason_code().map(SkillReasonCode::as_str))
    .bind(signal.session_id())
    .bind(signal.task_id())
    .execute(&mut **tx)
    .await?;

    let limit = match polarity {
        "POSITIVE" => MAX_SKILL_FEEDBACK_POSITIVE_EVIDENCE,
        "NEGATIVE" => MAX_SKILL_FEEDBACK_NEGATIVE_EVIDENCE,
        _ => return Err(anyhow!("unknown evidence polarity")),
    };
    sqlx::query(
        r#"
        DELETE FROM skill_effectiveness_evidence
        WHERE workspace_id = ?1
          AND stable_skill_name = ?2
          AND lifecycle_version_id = ?3
          AND polarity = ?4
          AND evidence_sequence NOT IN (
              SELECT evidence_sequence
              FROM skill_effectiveness_evidence
              WHERE workspace_id = ?1
                AND stable_skill_name = ?2
                AND lifecycle_version_id = ?3
                AND polarity = ?4
              ORDER BY occurred_at DESC, evidence_sequence DESC
              LIMIT ?5
          )
        "#,
    )
    .bind(signal.workspace_id())
    .bind(signal.stable_skill_name())
    .bind(lifecycle_version_id)
    .bind(polarity)
    .bind(limit as i64)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn trim_idempotency_keys(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    signal: &ValidatedSkillFeedbackSignal,
) -> Result<()> {
    sqlx::query(
        r#"
        DELETE FROM skill_effectiveness_idempotency_keys
        WHERE workspace_id = ?1
          AND stable_skill_name = ?2
          AND accepted_sequence NOT IN (
              SELECT accepted_sequence
              FROM skill_effectiveness_idempotency_keys
              WHERE workspace_id = ?1 AND stable_skill_name = ?2
              ORDER BY accepted_sequence DESC
              LIMIT ?3
          )
        "#,
    )
    .bind(signal.workspace_id())
    .bind(signal.stable_skill_name())
    .bind(SKILL_FEEDBACK_IDEMPOTENCY_WINDOW as i64)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

fn counter_column_for_signal(signal_kind: &SkillFeedbackSignalKind) -> Option<&'static str> {
    match signal_kind {
        SkillFeedbackSignalKind::Recommended => Some("recommended_count"),
        SkillFeedbackSignalKind::Selected => Some("selected_count"),
        SkillFeedbackSignalKind::Attached => Some("attached_count"),
        SkillFeedbackSignalKind::TaskSucceeded => Some("succeeded_outcome_count"),
        SkillFeedbackSignalKind::TaskFailed => Some("failed_outcome_count"),
        SkillFeedbackSignalKind::OperatorHelpful => Some("helpful_count"),
        SkillFeedbackSignalKind::OperatorUnhelpful => Some("unhelpful_count"),
        SkillFeedbackSignalKind::OperatorNeedsReview => Some("needs_review_count"),
        SkillFeedbackSignalKind::Skipped | SkillFeedbackSignalKind::Unknown(_) => None,
    }
}

fn evidence_polarity(signal_kind: &SkillFeedbackSignalKind) -> Option<&'static str> {
    match signal_kind {
        SkillFeedbackSignalKind::TaskSucceeded | SkillFeedbackSignalKind::OperatorHelpful => {
            Some("POSITIVE")
        }
        SkillFeedbackSignalKind::TaskFailed
        | SkillFeedbackSignalKind::OperatorUnhelpful
        | SkillFeedbackSignalKind::OperatorNeedsReview => Some("NEGATIVE"),
        SkillFeedbackSignalKind::Recommended
        | SkillFeedbackSignalKind::Selected
        | SkillFeedbackSignalKind::Attached
        | SkillFeedbackSignalKind::Skipped
        | SkillFeedbackSignalKind::Unknown(_) => None,
    }
}

async fn load_snapshot_from_pool(
    pool: &sqlx::SqlitePool,
    workspace_id: &str,
    stable_skill_name: &str,
    lifecycle_version_id: &str,
    generated_at: time::OffsetDateTime,
) -> Result<Option<SkillEffectivenessFeedbackSnapshot>> {
    let aggregate = sqlx::query(AGGREGATE_SELECT_SQL)
        .bind(workspace_id)
        .bind(stable_skill_name)
        .bind(lifecycle_version_id)
        .fetch_optional(pool)
        .await?;
    let Some(aggregate) = aggregate else {
        return Ok(None);
    };
    let reason_rows =
        load_reason_rows_from_pool(pool, workspace_id, stable_skill_name, lifecycle_version_id)
            .await?;
    let positive_rows = load_evidence_rows_from_pool(
        pool,
        workspace_id,
        stable_skill_name,
        lifecycle_version_id,
        "POSITIVE",
    )
    .await?;
    let negative_rows = load_evidence_rows_from_pool(
        pool,
        workspace_id,
        stable_skill_name,
        lifecycle_version_id,
        "NEGATIVE",
    )
    .await?;
    build_snapshot(
        aggregate,
        reason_rows,
        positive_rows,
        negative_rows,
        stable_skill_name,
        lifecycle_version_id,
        generated_at,
    )
}

async fn load_snapshot_in_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    workspace_id: &str,
    stable_skill_name: &str,
    lifecycle_version_id: &str,
    generated_at: time::OffsetDateTime,
) -> Result<Option<SkillEffectivenessFeedbackSnapshot>> {
    let aggregate = sqlx::query(AGGREGATE_SELECT_SQL)
        .bind(workspace_id)
        .bind(stable_skill_name)
        .bind(lifecycle_version_id)
        .fetch_optional(&mut **tx)
        .await?;
    let Some(aggregate) = aggregate else {
        return Ok(None);
    };
    let reason_rows =
        load_reason_rows_in_tx(tx, workspace_id, stable_skill_name, lifecycle_version_id).await?;
    let positive_rows = load_evidence_rows_in_tx(
        tx,
        workspace_id,
        stable_skill_name,
        lifecycle_version_id,
        "POSITIVE",
    )
    .await?;
    let negative_rows = load_evidence_rows_in_tx(
        tx,
        workspace_id,
        stable_skill_name,
        lifecycle_version_id,
        "NEGATIVE",
    )
    .await?;
    build_snapshot(
        aggregate,
        reason_rows,
        positive_rows,
        negative_rows,
        stable_skill_name,
        lifecycle_version_id,
        generated_at,
    )
}

const AGGREGATE_SELECT_SQL: &str = r#"
    SELECT recommended_count, selected_count, attached_count,
           succeeded_outcome_count, failed_outcome_count, helpful_count,
           unhelpful_count, needs_review_count
    FROM skill_effectiveness_aggregates
    WHERE workspace_id = ?1 AND stable_skill_name = ?2 AND lifecycle_version_id = ?3
"#;

async fn load_reason_rows_from_pool(
    pool: &sqlx::SqlitePool,
    workspace_id: &str,
    stable_skill_name: &str,
    lifecycle_version_id: &str,
) -> Result<Vec<SqliteRow>> {
    Ok(
        reason_query(workspace_id, stable_skill_name, lifecycle_version_id)
            .fetch_all(pool)
            .await?,
    )
}

async fn load_reason_rows_in_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    workspace_id: &str,
    stable_skill_name: &str,
    lifecycle_version_id: &str,
) -> Result<Vec<SqliteRow>> {
    Ok(
        reason_query(workspace_id, stable_skill_name, lifecycle_version_id)
            .fetch_all(&mut **tx)
            .await?,
    )
}

fn reason_query<'q>(
    workspace_id: &'q str,
    stable_skill_name: &'q str,
    lifecycle_version_id: &'q str,
) -> sqlx::query::Query<'q, sqlx::Sqlite, sqlx::sqlite::SqliteArguments<'q>> {
    sqlx::query(
        r#"
        SELECT reason_code, count
        FROM skill_effectiveness_reason_counts
        WHERE workspace_id = ?1 AND stable_skill_name = ?2 AND lifecycle_version_id = ?3
        ORDER BY count DESC, reason_code ASC
        "#,
    )
    .bind(workspace_id)
    .bind(stable_skill_name)
    .bind(lifecycle_version_id)
}

async fn load_evidence_rows_from_pool(
    pool: &sqlx::SqlitePool,
    workspace_id: &str,
    stable_skill_name: &str,
    lifecycle_version_id: &str,
    polarity: &str,
) -> Result<Vec<SqliteRow>> {
    Ok(evidence_query(
        workspace_id,
        stable_skill_name,
        lifecycle_version_id,
        polarity,
    )
    .fetch_all(pool)
    .await?)
}

async fn load_evidence_rows_in_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    workspace_id: &str,
    stable_skill_name: &str,
    lifecycle_version_id: &str,
    polarity: &str,
) -> Result<Vec<SqliteRow>> {
    Ok(evidence_query(
        workspace_id,
        stable_skill_name,
        lifecycle_version_id,
        polarity,
    )
    .fetch_all(&mut **tx)
    .await?)
}

fn evidence_query<'q>(
    workspace_id: &'q str,
    stable_skill_name: &'q str,
    lifecycle_version_id: &'q str,
    polarity: &'q str,
) -> sqlx::query::Query<'q, sqlx::Sqlite, sqlx::sqlite::SqliteArguments<'q>> {
    sqlx::query(
        r#"
        SELECT occurred_at, signal_kind, reason_code, session_id, task_id
        FROM skill_effectiveness_evidence
        WHERE workspace_id = ?1
          AND stable_skill_name = ?2
          AND lifecycle_version_id = ?3
          AND polarity = ?4
        ORDER BY occurred_at DESC, evidence_sequence DESC
        "#,
    )
    .bind(workspace_id)
    .bind(stable_skill_name)
    .bind(lifecycle_version_id)
    .bind(polarity)
}

fn build_snapshot(
    aggregate: SqliteRow,
    reason_rows: Vec<SqliteRow>,
    positive_rows: Vec<SqliteRow>,
    negative_rows: Vec<SqliteRow>,
    stable_skill_name: &str,
    lifecycle_version_id: &str,
    generated_at: time::OffsetDateTime,
) -> Result<Option<SkillEffectivenessFeedbackSnapshot>> {
    let mut skipped_reason_histogram = Vec::with_capacity(reason_rows.len());
    let mut repeated_setup_or_blocked_skip_count = 0_u64;
    for row in reason_rows {
        let reason_code = parse_reason_code(row.get::<String, _>("reason_code"))?;
        let count = i64_to_u64(row.get::<i64, _>("count"))?;
        if matches!(
            reason_code,
            SkillReasonCode::SetupRequired | SkillReasonCode::ScanBlocked
        ) {
            repeated_setup_or_blocked_skip_count = repeated_setup_or_blocked_skip_count
                .checked_add(count)
                .ok_or_else(|| anyhow!("skill feedback skip count overflow"))?;
        }
        skipped_reason_histogram.push(SkillFeedbackReasonCount { reason_code, count });
    }

    let succeeded_outcome_count = i64_to_u64(aggregate.get("succeeded_outcome_count"))?;
    let failed_outcome_count = i64_to_u64(aggregate.get("failed_outcome_count"))?;
    let helpful_count = i64_to_u64(aggregate.get("helpful_count"))?;
    let unhelpful_count = i64_to_u64(aggregate.get("unhelpful_count"))?;
    let needs_review_count = i64_to_u64(aggregate.get("needs_review_count"))?;
    let evaluation = evaluate_skill_effectiveness(SkillEffectivenessEvaluationInput {
        succeeded_outcome_count,
        failed_outcome_count,
        helpful_count,
        unhelpful_count,
        needs_review_count,
        repeated_setup_or_blocked_skip_count,
    })
    .map_err(|error| anyhow!("{error:?}"))?;

    let snapshot = SkillEffectivenessFeedbackSnapshot::new(SkillEffectivenessSnapshotInput {
        stable_skill_name: stable_skill_name.to_owned(),
        lifecycle_version_id: if lifecycle_version_id.is_empty() {
            None
        } else {
            Some(lifecycle_version_id.to_owned())
        },
        generated_at,
        recommended_count: i64_to_u64(aggregate.get("recommended_count"))?,
        selected_count: i64_to_u64(aggregate.get("selected_count"))?,
        attached_count: i64_to_u64(aggregate.get("attached_count"))?,
        skipped_reason_histogram,
        succeeded_outcome_count,
        failed_outcome_count,
        helpful_count,
        unhelpful_count,
        needs_review_count,
        posture: evaluation.posture,
        reason_codes: evaluation.reason_codes,
        next_action: evaluation.next_action,
        latest_positive_evidence: map_evidence_rows(positive_rows)?,
        latest_negative_evidence: map_evidence_rows(negative_rows)?,
    })
    .map_err(|error| anyhow!("{error:?}"))?;
    Ok(Some(snapshot))
}

fn map_evidence_rows(rows: Vec<SqliteRow>) -> Result<Vec<SkillFeedbackEvidence>> {
    rows.into_iter()
        .map(|row| {
            let reason_code = row
                .get::<Option<String>, _>("reason_code")
                .map(parse_reason_code)
                .transpose()?;
            Ok(SkillFeedbackEvidence {
                occurred_at: parse_timestamp(row.get::<String, _>("occurred_at").as_str())?,
                signal_kind: parse_signal_kind(row.get::<String, _>("signal_kind"))?,
                reason_code,
                session_id: row.get("session_id"),
                task_id: row.get("task_id"),
            })
        })
        .collect()
}

fn parse_signal_kind(value: String) -> Result<SkillFeedbackSignalKind> {
    parse_json_string_code(value)
}

fn parse_reason_code(value: String) -> Result<SkillReasonCode> {
    parse_json_string_code(value)
}

fn parse_json_string_code<T>(value: String) -> Result<T>
where
    T: serde::de::DeserializeOwned,
{
    let escaped = value.replace('\\', "\\\\").replace('"', "\\\"");
    serde_json::from_str(&format!("\"{escaped}\"")).map_err(Into::into)
}

fn i64_to_u64(value: i64) -> Result<u64> {
    u64::try_from(value).map_err(|_| anyhow!("negative skill feedback counter"))
}
