use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sqlx::Row;
use zen_agent_domain::{
    evaluate_skill_effectiveness, SkillEffectivenessEvaluationInput,
    SkillEffectivenessFeedbackSnapshot, SkillEffectivenessSnapshotInput, SkillFeedbackReasonCount,
    SkillFeedbackSignalKind, SkillReasonCode, ValidatedSkillFeedbackSignal,
};
use zen_agent_ports::{
    ApplySkillFeedbackSignalResult, SkillEffectivenessFeedbackQuery,
    SkillEffectivenessFeedbackStorePort, SkillFeedbackApplyStatus,
};

use super::session_store::format_timestamp;
use super::SqliteRuntimeStateStore;

const STABLE_SCOPE_VERSION_ID: &str = "";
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
        let reason_code = signal
            .reason_code()
            .ok_or_else(|| anyhow!("validated skipped feedback missing reason"))?;
        sqlx::query(
            r#"
            INSERT INTO skill_effectiveness_reason_counts (
                workspace_id, stable_skill_name, lifecycle_version_id, reason_code, count
            )
            VALUES (?1, ?2, ?3, ?4, 1)
            ON CONFLICT(workspace_id, stable_skill_name, lifecycle_version_id, reason_code)
            DO UPDATE SET count = count + 1
            "#,
        )
        .bind(signal.workspace_id())
        .bind(signal.stable_skill_name())
        .bind(lifecycle_version_id)
        .bind(reason_code.as_str())
        .execute(&mut **tx)
        .await?;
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
    build_snapshot(pool, aggregate, workspace_id, stable_skill_name, lifecycle_version_id, generated_at)
        .await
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
    build_snapshot(&mut **tx, aggregate, workspace_id, stable_skill_name, lifecycle_version_id, generated_at)
        .await
}

const AGGREGATE_SELECT_SQL: &str = r#"
    SELECT recommended_count, selected_count, attached_count,
           succeeded_outcome_count, failed_outcome_count, helpful_count,
           unhelpful_count, needs_review_count
    FROM skill_effectiveness_aggregates
    WHERE workspace_id = ?1 AND stable_skill_name = ?2 AND lifecycle_version_id = ?3
"#;

async fn build_snapshot<'e, E>(
    executor: E,
    aggregate: sqlx::sqlite::SqliteRow,
    workspace_id: &str,
    stable_skill_name: &str,
    lifecycle_version_id: &str,
    generated_at: time::OffsetDateTime,
) -> Result<Option<SkillEffectivenessFeedbackSnapshot>>
where
    E: sqlx::Executor<'e, Database = sqlx::Sqlite>,
{
    let reason_rows = sqlx::query(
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
    .fetch_all(executor)
    .await?;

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
        latest_positive_evidence: Vec::new(),
        latest_negative_evidence: Vec::new(),
    })
    .map_err(|error| anyhow!("{error:?}"))?;
    Ok(Some(snapshot))
}

fn parse_reason_code(value: String) -> Result<SkillReasonCode> {
    serde_json::from_value(serde_json::Value::String(value)).map_err(Into::into)
}

fn i64_to_u64(value: i64) -> Result<u64> {
    u64::try_from(value).map_err(|_| anyhow!("negative skill feedback counter"))
}
