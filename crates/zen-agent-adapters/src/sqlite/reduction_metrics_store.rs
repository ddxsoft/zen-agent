use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sqlx::Row;
use zen_agent_domain::{
    ContextPolicySource, ReductionApplyMode, ReductionInvocationKind,
    ReductionInvocationMetricSample, ReductionMetricsComparabilityKey, ReductionMetricsRollup,
    ReductionMetricsWindow,
};
use zen_agent_ports::ReductionMetricsStorePort;

use super::SqliteRuntimeStateStore;

#[async_trait]
impl ReductionMetricsStorePort for SqliteRuntimeStateStore {
    async fn append_reduction_invocation_metric_sample(
        &self,
        sample: ReductionInvocationMetricSample,
    ) -> Result<()> {
        sqlx::query(
            r#"
            INSERT INTO reduction_invocation_metric_samples (
                sample_id,
                workspace_id,
                session_id,
                task_id,
                policy_digest,
                policy_source,
                provider,
                model,
                effective_max_context_units,
                invocation_kind,
                sample_schema_revision,
                effective_units_before,
                effective_units_after,
                reduction_apply_mode,
                reduction_outcome,
                reduction_stage,
                context_exhausted,
                compaction_disabled,
                replay_baseline_skipped,
                degraded_reason,
                recorded_at_unix_secs
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21)
            "#,
        )
        .bind(&sample.sample_id)
        .bind(&sample.comparability_key.workspace_id)
        .bind(&sample.session_id)
        .bind(sample.task_id.as_deref())
        .bind(&sample.comparability_key.policy_digest)
        .bind(policy_source_as_str(sample.comparability_key.policy_source))
        .bind(&sample.comparability_key.provider)
        .bind(&sample.comparability_key.model)
        .bind(i64::from(sample.comparability_key.effective_max_context_units))
        .bind(sample.comparability_key.invocation_kind.as_str())
        .bind(i64::from(sample.comparability_key.sample_schema_revision))
        .bind(i64::from(sample.effective_units_before))
        .bind(i64::from(sample.effective_units_after))
        .bind(sample.reduction_apply_mode.canonical_name())
        .bind(&sample.reduction_outcome)
        .bind(&sample.reduction_stage)
        .bind(bool_to_i64(sample.context_exhausted))
        .bind(bool_to_i64(sample.compaction_disabled))
        .bind(bool_to_i64(sample.replay_baseline_skipped))
        .bind(sample.degraded_reason.as_deref())
        .bind(sample.recorded_at_unix_secs)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn get_reduction_metrics_rollup(
        &self,
        key: ReductionMetricsComparabilityKey,
        window: ReductionMetricsWindow,
    ) -> Result<ReductionMetricsRollup> {
        let rows = sqlx::query(
            r#"
            SELECT sample_id,
                   workspace_id,
                   session_id,
                   task_id,
                   policy_digest,
                   policy_source,
                   provider,
                   model,
                   effective_max_context_units,
                   invocation_kind,
                   sample_schema_revision,
                   effective_units_before,
                   effective_units_after,
                   reduction_apply_mode,
                   reduction_outcome,
                   reduction_stage,
                   context_exhausted,
                   compaction_disabled,
                   replay_baseline_skipped,
                   degraded_reason,
                   recorded_at_unix_secs
            FROM reduction_invocation_metric_samples
            WHERE workspace_id = ?1
              AND policy_digest = ?2
              AND policy_source = ?3
              AND provider = ?4
              AND model = ?5
              AND effective_max_context_units = ?6
              AND invocation_kind = ?7
              AND sample_schema_revision = ?8
              AND recorded_at_unix_secs >= ?9
              AND recorded_at_unix_secs < ?10
            ORDER BY recorded_at_unix_secs ASC, sample_id ASC
            "#,
        )
        .bind(&key.workspace_id)
        .bind(&key.policy_digest)
        .bind(policy_source_as_str(key.policy_source))
        .bind(&key.provider)
        .bind(&key.model)
        .bind(i64::from(key.effective_max_context_units))
        .bind(key.invocation_kind.as_str())
        .bind(i64::from(key.sample_schema_revision))
        .bind(window.start_unix_secs)
        .bind(window.end_unix_secs)
        .fetch_all(&self.pool)
        .await?;
        let samples = rows
            .into_iter()
            .map(map_reduction_metric_sample_row)
            .collect::<Result<Vec<_>>>()?;

        Ok(ReductionMetricsRollup::from_samples(window, key, &samples))
    }

    async fn list_reduction_metrics_rollups_for_workspace(
        &self,
        workspace_id: String,
        window: ReductionMetricsWindow,
    ) -> Result<Vec<ReductionMetricsRollup>> {
        let rows = sqlx::query(
            r#"
            SELECT DISTINCT workspace_id,
                            policy_digest,
                            policy_source,
                            provider,
                            model,
                            effective_max_context_units,
                            invocation_kind,
                            sample_schema_revision
            FROM reduction_invocation_metric_samples
            WHERE workspace_id = ?1
              AND recorded_at_unix_secs >= ?2
              AND recorded_at_unix_secs < ?3
            ORDER BY policy_source ASC,
                     policy_digest ASC,
                     provider ASC,
                     model ASC,
                     effective_max_context_units ASC,
                     invocation_kind ASC,
                     sample_schema_revision ASC
            "#,
        )
        .bind(&workspace_id)
        .bind(window.start_unix_secs)
        .bind(window.end_unix_secs)
        .fetch_all(&self.pool)
        .await?;

        let mut rollups = Vec::with_capacity(rows.len());
        for row in rows {
            let key = map_reduction_metrics_key_row(row)?;
            rollups.push(
                self.get_reduction_metrics_rollup(key, window.clone())
                    .await?,
            );
        }
        Ok(rollups)
    }
}

fn map_reduction_metric_sample_row(
    row: sqlx::sqlite::SqliteRow,
) -> Result<ReductionInvocationMetricSample> {
    Ok(ReductionInvocationMetricSample {
        sample_id: row.get("sample_id"),
        task_id: row.get("task_id"),
        session_id: row.get("session_id"),
        comparability_key: ReductionMetricsComparabilityKey {
            workspace_id: row.get("workspace_id"),
            policy_digest: row.get("policy_digest"),
            policy_source: parse_policy_source(row.get::<&str, _>("policy_source"))?,
            provider: row.get("provider"),
            model: row.get("model"),
            effective_max_context_units: i64_to_u32(row.get("effective_max_context_units"))?,
            invocation_kind: parse_invocation_kind(row.get::<&str, _>("invocation_kind"))?,
            sample_schema_revision: i64_to_u32(row.get("sample_schema_revision"))?,
        },
        effective_units_before: i64_to_u32(row.get("effective_units_before"))?,
        effective_units_after: i64_to_u32(row.get("effective_units_after"))?,
        reduction_apply_mode: parse_apply_mode(row.get::<&str, _>("reduction_apply_mode"))?,
        reduction_outcome: row.get("reduction_outcome"),
        reduction_stage: row.get("reduction_stage"),
        context_exhausted: row.get::<i64, _>("context_exhausted") != 0,
        compaction_disabled: row.get::<i64, _>("compaction_disabled") != 0,
        replay_baseline_skipped: row.get::<i64, _>("replay_baseline_skipped") != 0,
        degraded_reason: row.get("degraded_reason"),
        recorded_at_unix_secs: row.get("recorded_at_unix_secs"),
    })
}

fn map_reduction_metrics_key_row(
    row: sqlx::sqlite::SqliteRow,
) -> Result<ReductionMetricsComparabilityKey> {
    Ok(ReductionMetricsComparabilityKey {
        workspace_id: row.get("workspace_id"),
        policy_digest: row.get("policy_digest"),
        policy_source: parse_policy_source(row.get::<&str, _>("policy_source"))?,
        provider: row.get("provider"),
        model: row.get("model"),
        effective_max_context_units: i64_to_u32(row.get("effective_max_context_units"))?,
        invocation_kind: parse_invocation_kind(row.get::<&str, _>("invocation_kind"))?,
        sample_schema_revision: i64_to_u32(row.get("sample_schema_revision"))?,
    })
}

fn policy_source_as_str(source: ContextPolicySource) -> &'static str {
    match source {
        ContextPolicySource::WorkspaceOverride => "workspace_override",
        ContextPolicySource::ProviderMetadata => "provider_metadata",
        ContextPolicySource::ReleaseDefault => "release_default",
        ContextPolicySource::Degraded => "degraded",
    }
}

fn parse_policy_source(value: &str) -> Result<ContextPolicySource> {
    match value {
        "workspace_override" => Ok(ContextPolicySource::WorkspaceOverride),
        "provider_metadata" => Ok(ContextPolicySource::ProviderMetadata),
        "release_default" => Ok(ContextPolicySource::ReleaseDefault),
        "degraded" => Ok(ContextPolicySource::Degraded),
        _ => Err(anyhow!(
            "unsupported reduction metrics policy source: {value}"
        )),
    }
}

fn parse_invocation_kind(value: &str) -> Result<ReductionInvocationKind> {
    match value {
        "submit_prompt" => Ok(ReductionInvocationKind::SubmitPrompt),
        "tool_loop_recheck" => Ok(ReductionInvocationKind::ToolLoopRecheck),
        _ => Err(anyhow!(
            "unsupported reduction metrics invocation kind: {value}"
        )),
    }
}

fn parse_apply_mode(value: &str) -> Result<ReductionApplyMode> {
    match value {
        "in_place_mutate" => Ok(ReductionApplyMode::InPlaceMutate),
        "projection_reload" => Ok(ReductionApplyMode::ProjectionReload),
        "no_apply" => Ok(ReductionApplyMode::NoApply),
        _ => Err(anyhow!("unsupported reduction metrics apply mode: {value}")),
    }
}

fn bool_to_i64(value: bool) -> i64 {
    if value {
        1
    } else {
        0
    }
}

fn i64_to_u32(value: i64) -> Result<u32> {
    value
        .try_into()
        .map_err(|_| anyhow!("invalid unsigned reduction metrics value: {value}"))
}
