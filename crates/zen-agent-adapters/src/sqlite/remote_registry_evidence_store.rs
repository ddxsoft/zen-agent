// Refresh evidence is for skill/package registries and is never an MCP candidate payload.
use anyhow::Result;
use async_trait::async_trait;
use sqlx::Row;
use zen_agent_domain::RemoteRegistryRefreshEvidence;
use zen_agent_ports::{RemoteRegistryEvidenceQuery, RemoteRegistryEvidenceStorePort};

use super::SqliteRuntimeStateStore;

#[async_trait]
impl RemoteRegistryEvidenceStorePort for SqliteRuntimeStateStore {
    async fn record_remote_registry_refresh_evidence(
        &self,
        evidence: RemoteRegistryRefreshEvidence,
    ) -> Result<RemoteRegistryRefreshEvidence> {
        let payload_json = serde_json::to_string(&evidence)?;
        sqlx::query(
            r#"
            INSERT OR REPLACE INTO remote_registry_refresh_evidence (
                evidence_id,
                registry_id,
                payload_json,
                reason_code,
                refreshed_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5)
            "#,
        )
        .bind(evidence.evidence_id.clone())
        .bind(evidence.registry_id.clone())
        .bind(payload_json)
        .bind(evidence.reason_code.clone())
        .bind(evidence.refreshed_at.clone())
        .execute(&self.pool)
        .await?;

        Ok(evidence)
    }

    async fn latest_remote_registry_refresh_evidence(
        &self,
        registry_id: &str,
    ) -> Result<Option<RemoteRegistryRefreshEvidence>> {
        let row = sqlx::query(
            r#"
            SELECT payload_json
            FROM remote_registry_refresh_evidence
            WHERE registry_id = ?1
            ORDER BY refreshed_at DESC, evidence_id DESC
            LIMIT 1
            "#,
        )
        .bind(registry_id)
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_remote_registry_evidence_row).transpose()
    }

    async fn list_remote_registry_refresh_evidence(
        &self,
        query: RemoteRegistryEvidenceQuery,
    ) -> Result<Vec<RemoteRegistryRefreshEvidence>> {
        let limit = query.limit.clamp(1, 500) as i64;
        let rows = if let Some(registry_id) = query.registry_id {
            sqlx::query(
                r#"
                SELECT payload_json
                FROM remote_registry_refresh_evidence
                WHERE registry_id = ?1
                ORDER BY refreshed_at DESC, evidence_id DESC
                LIMIT ?2
                "#,
            )
            .bind(registry_id)
            .bind(limit)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query(
                r#"
                SELECT payload_json
                FROM remote_registry_refresh_evidence
                ORDER BY refreshed_at DESC, evidence_id DESC
                LIMIT ?1
                "#,
            )
            .bind(limit)
            .fetch_all(&self.pool)
            .await?
        };

        rows.into_iter()
            .map(map_remote_registry_evidence_row)
            .collect()
    }
}

fn map_remote_registry_evidence_row(
    row: sqlx::sqlite::SqliteRow,
) -> Result<RemoteRegistryRefreshEvidence> {
    let payload_json: String = row.try_get("payload_json")?;
    Ok(serde_json::from_str(&payload_json)?)
}
