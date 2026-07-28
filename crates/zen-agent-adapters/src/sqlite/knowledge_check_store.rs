use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sqlx::Row;
use time::OffsetDateTime;
use zen_agent_domain::{KnowledgeBackendId, KnowledgeReasonCode};
use zen_agent_ports::{
    KnowledgeCheckEvidence, KnowledgeCheckLatencyBucket, KnowledgeCheckState,
    KnowledgeCheckStorePort,
};

use super::SqliteRuntimeStateStore;

#[async_trait]
impl KnowledgeCheckStorePort for SqliteRuntimeStateStore {
    async fn upsert_latest(
        &self,
        evidence: KnowledgeCheckEvidence,
    ) -> Result<KnowledgeCheckEvidence> {
        let checked_at_unix_nanos = i64::try_from(evidence.checked_at.unix_timestamp_nanos())
            .map_err(|_| anyhow!("knowledge check timestamp is outside sqlite range"))?;
        sqlx::query(
            r#"
            INSERT INTO knowledge_check_evidence (
                backend_id,
                state,
                reason_code,
                inspected_count,
                readable_count,
                failure_count,
                latency_bucket,
                checked_at_unix_nanos
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
            ON CONFLICT(backend_id) DO UPDATE SET
                state = excluded.state,
                reason_code = excluded.reason_code,
                inspected_count = excluded.inspected_count,
                readable_count = excluded.readable_count,
                failure_count = excluded.failure_count,
                latency_bucket = excluded.latency_bucket,
                checked_at_unix_nanos = excluded.checked_at_unix_nanos
            WHERE excluded.checked_at_unix_nanos
                >= knowledge_check_evidence.checked_at_unix_nanos
            "#,
        )
        .bind(evidence.backend_id.as_str())
        .bind(check_state_name(evidence.state))
        .bind(evidence.reason_code.as_str())
        .bind(i64::from(evidence.inspected_count))
        .bind(i64::from(evidence.readable_count))
        .bind(i64::from(evidence.failure_count))
        .bind(latency_bucket_name(evidence.latency_bucket))
        .bind(checked_at_unix_nanos)
        .execute(&self.pool)
        .await?;

        self.latest(&evidence.backend_id)
            .await?
            .ok_or_else(|| anyhow!("knowledge check evidence missing after upsert"))
    }

    async fn latest(
        &self,
        backend_id: &KnowledgeBackendId,
    ) -> Result<Option<KnowledgeCheckEvidence>> {
        let row = sqlx::query(
            r#"
            SELECT backend_id, state, reason_code, inspected_count, readable_count,
                   failure_count, latency_bucket, checked_at_unix_nanos
            FROM knowledge_check_evidence
            WHERE backend_id = ?1
            "#,
        )
        .bind(backend_id.as_str())
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_evidence_row).transpose()
    }

    async fn list_latest(&self) -> Result<Vec<KnowledgeCheckEvidence>> {
        sqlx::query(
            r#"
            SELECT backend_id, state, reason_code, inspected_count, readable_count,
                   failure_count, latency_bucket, checked_at_unix_nanos
            FROM knowledge_check_evidence
            ORDER BY backend_id ASC
            "#,
        )
        .fetch_all(&self.pool)
        .await?
        .into_iter()
        .map(map_evidence_row)
        .collect()
    }
}

fn map_evidence_row(row: sqlx::sqlite::SqliteRow) -> Result<KnowledgeCheckEvidence> {
    let reason_code_raw = row.get::<String, _>("reason_code");
    let reason_code = KnowledgeReasonCode::from_code_lossy(&reason_code_raw);
    if reason_code.as_str() != reason_code_raw {
        return Err(anyhow!(
            "unknown knowledge check reason code in persisted evidence"
        ));
    }
    let checked_at_unix_nanos = row.get::<i64, _>("checked_at_unix_nanos");
    Ok(KnowledgeCheckEvidence {
        backend_id: KnowledgeBackendId::new(row.get::<String, _>("backend_id"))?,
        state: parse_check_state(&row.get::<String, _>("state"))?,
        reason_code,
        inspected_count: parse_count(row.get("inspected_count"))?,
        readable_count: parse_count(row.get("readable_count"))?,
        failure_count: parse_count(row.get("failure_count"))?,
        latency_bucket: parse_latency_bucket(&row.get::<String, _>("latency_bucket"))?,
        checked_at: OffsetDateTime::from_unix_timestamp_nanos(i128::from(checked_at_unix_nanos))?,
    })
}

fn parse_count(value: i64) -> Result<u32> {
    u32::try_from(value).map_err(|_| anyhow!("invalid knowledge check evidence count"))
}

fn check_state_name(state: KnowledgeCheckState) -> &'static str {
    match state {
        KnowledgeCheckState::Ready => "ready",
        KnowledgeCheckState::Degraded => "degraded",
        KnowledgeCheckState::Blocked => "blocked",
    }
}

fn parse_check_state(value: &str) -> Result<KnowledgeCheckState> {
    match value {
        "ready" => Ok(KnowledgeCheckState::Ready),
        "degraded" => Ok(KnowledgeCheckState::Degraded),
        "blocked" => Ok(KnowledgeCheckState::Blocked),
        _ => Err(anyhow!(
            "unknown knowledge check state in persisted evidence"
        )),
    }
}

fn latency_bucket_name(bucket: KnowledgeCheckLatencyBucket) -> &'static str {
    match bucket {
        KnowledgeCheckLatencyBucket::Under10Ms => "under_10_ms",
        KnowledgeCheckLatencyBucket::Under50Ms => "under_50_ms",
        KnowledgeCheckLatencyBucket::Under200Ms => "under_200_ms",
        KnowledgeCheckLatencyBucket::UnderOneSecond => "under_one_second",
        KnowledgeCheckLatencyBucket::AtLeastOneSecond => "at_least_one_second",
    }
}

fn parse_latency_bucket(value: &str) -> Result<KnowledgeCheckLatencyBucket> {
    match value {
        "under_10_ms" => Ok(KnowledgeCheckLatencyBucket::Under10Ms),
        "under_50_ms" => Ok(KnowledgeCheckLatencyBucket::Under50Ms),
        "under_200_ms" => Ok(KnowledgeCheckLatencyBucket::Under200Ms),
        "under_one_second" => Ok(KnowledgeCheckLatencyBucket::UnderOneSecond),
        "at_least_one_second" => Ok(KnowledgeCheckLatencyBucket::AtLeastOneSecond),
        _ => Err(anyhow!(
            "unknown knowledge check latency bucket in persisted evidence"
        )),
    }
}
