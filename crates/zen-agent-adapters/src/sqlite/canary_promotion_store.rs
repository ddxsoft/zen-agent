use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sqlx::Row;
use zen_agent_domain::{
    CanaryPromotionRecord, CanarySloVerdict, ContextPolicySource, ReductionInvocationKind,
    ReductionMetricsWindow,
};
use zen_agent_ports::CanaryPromotionStorePort;

use super::SqliteRuntimeStateStore;

#[async_trait]
impl CanaryPromotionStorePort for SqliteRuntimeStateStore {
    async fn append_canary_promotion_record(&self, record: CanaryPromotionRecord) -> Result<()> {
        sqlx::query(
            r#"
            INSERT INTO canary_promotion_records (
                record_id,
                workspace_id,
                baseline_policy_digest,
                canary_policy_digest,
                baseline_policy_source,
                canary_policy_source,
                provider,
                model,
                effective_max_context_units,
                invocation_kind,
                sample_schema_revision,
                baseline_window_start_unix_secs,
                baseline_window_end_unix_secs,
                canary_window_start_unix_secs,
                canary_window_end_unix_secs,
                baseline_eligible_invocation_count,
                canary_eligible_invocation_count,
                baseline_context_exhausted_rate_bps,
                canary_context_exhausted_rate_bps,
                baseline_compaction_disabled_rate_bps,
                canary_compaction_disabled_rate_bps,
                baseline_replay_baseline_skip_rate_bps,
                canary_replay_baseline_skip_rate_bps,
                baseline_llm_attempt_count,
                canary_llm_attempt_count,
                baseline_llm_breaker_open_count,
                canary_llm_breaker_open_count,
                baseline_llm_validation_failure_count,
                canary_llm_validation_failure_count,
                baseline_llm_provider_timeout_count,
                canary_llm_provider_timeout_count,
                baseline_pressure_p95_x100,
                canary_pressure_p95_x100,
                pressure_improvement_x100,
                degraded_reason_nonzero,
                slo_verdict,
                insufficient_data_reason,
                rollback_owner,
                operator_note,
                recorded_at_unix_secs
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16,
                    ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28, ?29, ?30, ?31,
                    ?32, ?33, ?34, ?35, ?36, ?37, ?38, ?39, ?40)
            "#,
        )
        .bind(&record.record_id)
        .bind(&record.workspace_id)
        .bind(&record.baseline_policy_digest)
        .bind(&record.canary_policy_digest)
        .bind(policy_source_as_str(record.baseline_policy_source))
        .bind(policy_source_as_str(record.canary_policy_source))
        .bind(&record.provider)
        .bind(&record.model)
        .bind(i64::from(record.effective_max_context_units))
        .bind(invocation_kind_as_str(record.invocation_kind))
        .bind(i64::from(record.sample_schema_revision))
        .bind(record.baseline_window.start_unix_secs)
        .bind(record.baseline_window.end_unix_secs)
        .bind(record.canary_window.start_unix_secs)
        .bind(record.canary_window.end_unix_secs)
        .bind(u64_to_i64(record.baseline_eligible_invocation_count)?)
        .bind(u64_to_i64(record.canary_eligible_invocation_count)?)
        .bind(i64::from(record.baseline_context_exhausted_rate_bps))
        .bind(i64::from(record.canary_context_exhausted_rate_bps))
        .bind(i64::from(record.baseline_compaction_disabled_rate_bps))
        .bind(i64::from(record.canary_compaction_disabled_rate_bps))
        .bind(i64::from(record.baseline_replay_baseline_skip_rate_bps))
        .bind(i64::from(record.canary_replay_baseline_skip_rate_bps))
        .bind(u64_to_i64(record.baseline_llm_attempt_count)?)
        .bind(u64_to_i64(record.canary_llm_attempt_count)?)
        .bind(u64_to_i64(record.baseline_llm_breaker_open_count)?)
        .bind(u64_to_i64(record.canary_llm_breaker_open_count)?)
        .bind(u64_to_i64(record.baseline_llm_validation_failure_count)?)
        .bind(u64_to_i64(record.canary_llm_validation_failure_count)?)
        .bind(u64_to_i64(record.baseline_llm_provider_timeout_count)?)
        .bind(u64_to_i64(record.canary_llm_provider_timeout_count)?)
        .bind(record.baseline_pressure_p95_x100.map(i64::from))
        .bind(record.canary_pressure_p95_x100.map(i64::from))
        .bind(record.pressure_improvement_x100.map(i64::from))
        .bind(bool_to_i64(record.degraded_reason_nonzero))
        .bind(verdict_as_str(record.slo_verdict))
        .bind(record.insufficient_data_reason.as_deref())
        .bind(&record.rollback_owner)
        .bind(record.operator_note.as_deref())
        .bind(record.recorded_at_unix_secs)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn get_canary_promotion_record(
        &self,
        record_id: String,
    ) -> Result<Option<CanaryPromotionRecord>> {
        let row = sqlx::query(
            r#"
            SELECT *
            FROM canary_promotion_records
            WHERE record_id = ?1
            "#,
        )
        .bind(record_id)
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_record_row).transpose()
    }

    async fn list_canary_promotion_records_for_workspace(
        &self,
        workspace_id: String,
        limit: usize,
    ) -> Result<Vec<CanaryPromotionRecord>> {
        let rows = sqlx::query(
            r#"
            SELECT *
            FROM canary_promotion_records
            WHERE workspace_id = ?1
            ORDER BY recorded_at_unix_secs DESC, record_id DESC
            LIMIT ?2
            "#,
        )
        .bind(workspace_id)
        .bind(limit.min(i64::MAX as usize) as i64)
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter().map(map_record_row).collect()
    }
}

fn map_record_row(row: sqlx::sqlite::SqliteRow) -> Result<CanaryPromotionRecord> {
    Ok(CanaryPromotionRecord {
        record_id: row.get("record_id"),
        workspace_id: row.get("workspace_id"),
        baseline_policy_digest: row.get("baseline_policy_digest"),
        canary_policy_digest: row.get("canary_policy_digest"),
        baseline_policy_source: parse_policy_source(row.get::<&str, _>("baseline_policy_source"))?,
        canary_policy_source: parse_policy_source(row.get::<&str, _>("canary_policy_source"))?,
        provider: row.get("provider"),
        model: row.get("model"),
        effective_max_context_units: i64_to_u32(row.get("effective_max_context_units"))?,
        invocation_kind: parse_invocation_kind(row.get::<&str, _>("invocation_kind"))?,
        sample_schema_revision: i64_to_u32(row.get("sample_schema_revision"))?,
        baseline_window: ReductionMetricsWindow {
            start_unix_secs: row.get("baseline_window_start_unix_secs"),
            end_unix_secs: row.get("baseline_window_end_unix_secs"),
        },
        canary_window: ReductionMetricsWindow {
            start_unix_secs: row.get("canary_window_start_unix_secs"),
            end_unix_secs: row.get("canary_window_end_unix_secs"),
        },
        baseline_eligible_invocation_count: i64_to_u64(
            row.get("baseline_eligible_invocation_count"),
        )?,
        canary_eligible_invocation_count: i64_to_u64(row.get("canary_eligible_invocation_count"))?,
        baseline_context_exhausted_rate_bps: i64_to_u32(
            row.get("baseline_context_exhausted_rate_bps"),
        )?,
        canary_context_exhausted_rate_bps: i64_to_u32(
            row.get("canary_context_exhausted_rate_bps"),
        )?,
        baseline_compaction_disabled_rate_bps: i64_to_u32(
            row.get("baseline_compaction_disabled_rate_bps"),
        )?,
        canary_compaction_disabled_rate_bps: i64_to_u32(
            row.get("canary_compaction_disabled_rate_bps"),
        )?,
        baseline_replay_baseline_skip_rate_bps: i64_to_u32(
            row.get("baseline_replay_baseline_skip_rate_bps"),
        )?,
        canary_replay_baseline_skip_rate_bps: i64_to_u32(
            row.get("canary_replay_baseline_skip_rate_bps"),
        )?,
        baseline_llm_attempt_count: i64_to_u64(row.get("baseline_llm_attempt_count"))?,
        canary_llm_attempt_count: i64_to_u64(row.get("canary_llm_attempt_count"))?,
        baseline_llm_breaker_open_count: i64_to_u64(row.get("baseline_llm_breaker_open_count"))?,
        canary_llm_breaker_open_count: i64_to_u64(row.get("canary_llm_breaker_open_count"))?,
        baseline_llm_validation_failure_count: i64_to_u64(
            row.get("baseline_llm_validation_failure_count"),
        )?,
        canary_llm_validation_failure_count: i64_to_u64(
            row.get("canary_llm_validation_failure_count"),
        )?,
        baseline_llm_provider_timeout_count: i64_to_u64(
            row.get("baseline_llm_provider_timeout_count"),
        )?,
        canary_llm_provider_timeout_count: i64_to_u64(
            row.get("canary_llm_provider_timeout_count"),
        )?,
        baseline_pressure_p95_x100: optional_i64_to_u32(row.get("baseline_pressure_p95_x100"))?,
        canary_pressure_p95_x100: optional_i64_to_u32(row.get("canary_pressure_p95_x100"))?,
        pressure_improvement_x100: optional_i64_to_i32(row.get("pressure_improvement_x100"))?,
        degraded_reason_nonzero: row.get::<i64, _>("degraded_reason_nonzero") != 0,
        slo_verdict: parse_verdict(row.get::<&str, _>("slo_verdict"))?,
        insufficient_data_reason: row.get("insufficient_data_reason"),
        rollback_owner: row.get("rollback_owner"),
        operator_note: row.get("operator_note"),
        recorded_at_unix_secs: row.get("recorded_at_unix_secs"),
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
            "unsupported canary promotion policy source: {value}"
        )),
    }
}

fn invocation_kind_as_str(kind: ReductionInvocationKind) -> &'static str {
    match kind {
        ReductionInvocationKind::SubmitPrompt => "submit_prompt",
        ReductionInvocationKind::ToolLoopRecheck => "tool_loop_recheck",
    }
}

fn parse_invocation_kind(value: &str) -> Result<ReductionInvocationKind> {
    match value {
        "submit_prompt" => Ok(ReductionInvocationKind::SubmitPrompt),
        "tool_loop_recheck" => Ok(ReductionInvocationKind::ToolLoopRecheck),
        _ => Err(anyhow!(
            "unsupported canary promotion invocation kind: {value}"
        )),
    }
}

fn verdict_as_str(verdict: CanarySloVerdict) -> &'static str {
    match verdict {
        CanarySloVerdict::InsufficientData => "insufficient_data",
        CanarySloVerdict::Pass => "pass",
        CanarySloVerdict::Fail => "fail",
        CanarySloVerdict::Stopped => "stopped",
    }
}

fn parse_verdict(value: &str) -> Result<CanarySloVerdict> {
    match value {
        "insufficient_data" => Ok(CanarySloVerdict::InsufficientData),
        "pass" => Ok(CanarySloVerdict::Pass),
        "fail" => Ok(CanarySloVerdict::Fail),
        "stopped" => Ok(CanarySloVerdict::Stopped),
        _ => Err(anyhow!("unsupported canary promotion verdict: {value}")),
    }
}

fn bool_to_i64(value: bool) -> i64 {
    if value {
        1
    } else {
        0
    }
}

fn u64_to_i64(value: u64) -> Result<i64> {
    value
        .try_into()
        .map_err(|_| anyhow!("invalid canary promotion u64 value: {value}"))
}

fn i64_to_u64(value: i64) -> Result<u64> {
    value
        .try_into()
        .map_err(|_| anyhow!("invalid canary promotion unsigned value: {value}"))
}

fn i64_to_u32(value: i64) -> Result<u32> {
    value
        .try_into()
        .map_err(|_| anyhow!("invalid canary promotion u32 value: {value}"))
}

fn optional_i64_to_u32(value: Option<i64>) -> Result<Option<u32>> {
    value.map(i64_to_u32).transpose()
}

fn optional_i64_to_i32(value: Option<i64>) -> Result<Option<i32>> {
    value
        .map(|value| {
            value
                .try_into()
                .map_err(|_| anyhow!("invalid canary promotion i32 value: {value}"))
        })
        .transpose()
}
