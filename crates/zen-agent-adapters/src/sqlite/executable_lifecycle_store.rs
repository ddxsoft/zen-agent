use anyhow::Result;
use async_trait::async_trait;
use sqlx::Row;
use zen_agent_domain::{ExecutableSourceLifecycleEvidence, WorkspaceId};
use zen_agent_ports::{ExecutableSourceLifecycleQuery, ExecutableSourceLifecycleStorePort};

use super::SqliteRuntimeStateStore;

#[async_trait]
impl ExecutableSourceLifecycleStorePort for SqliteRuntimeStateStore {
    async fn record_executable_source_lifecycle_evidence(
        &self,
        evidence: ExecutableSourceLifecycleEvidence,
    ) -> Result<()> {
        sqlx::query(
            r#"
            INSERT INTO executable_source_lifecycle_evidence (
                evidence_id,
                workspace_id,
                source_kind,
                source_id,
                tool_names_json,
                action,
                previous_state,
                next_state,
                reason_code,
                reason,
                operator_intent_id,
                trust_state,
                credential_refs_json,
                manifest_digest,
                tool_metadata_digest,
                rollback_posture,
                next_action,
                recorded_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)
            "#,
        )
        .bind(evidence.evidence_id)
        .bind(evidence.workspace_id)
        .bind(evidence.source_kind)
        .bind(evidence.source_id)
        .bind(serde_json::to_string(&evidence.tool_names)?)
        .bind(evidence.action)
        .bind(evidence.previous_state)
        .bind(evidence.next_state)
        .bind(evidence.reason_code)
        .bind(evidence.reason)
        .bind(evidence.operator_intent_id)
        .bind(evidence.trust_state)
        .bind(serde_json::to_string(&evidence.credential_refs)?)
        .bind(evidence.manifest_digest)
        .bind(evidence.tool_metadata_digest)
        .bind(evidence.rollback_posture)
        .bind(evidence.next_action)
        .bind(evidence.recorded_at)
        .execute(&self.pool)
        .await?;

        Ok(())
    }

    async fn latest_executable_source_lifecycle_evidence(
        &self,
        workspace_id: &WorkspaceId,
        source_kind: &str,
        source_id: &str,
    ) -> Result<Option<ExecutableSourceLifecycleEvidence>> {
        let row = sqlx::query(
            r#"
            SELECT *
            FROM executable_source_lifecycle_evidence
            WHERE workspace_id = ?1 AND source_kind = ?2 AND source_id = ?3
            ORDER BY recorded_at DESC, evidence_id DESC
            LIMIT 1
            "#,
        )
        .bind(&workspace_id.0)
        .bind(source_kind)
        .bind(source_id)
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_lifecycle_evidence_row).transpose()
    }

    async fn list_executable_source_lifecycle_evidence(
        &self,
        query: ExecutableSourceLifecycleQuery,
    ) -> Result<Vec<ExecutableSourceLifecycleEvidence>> {
        let limit = if query.limit == 0 {
            100_i64
        } else {
            query.limit.min(100) as i64
        };
        let rows = match (query.source_kind, query.source_id) {
            (Some(source_kind), Some(source_id)) => {
                sqlx::query(
                    r#"
                    SELECT *
                    FROM executable_source_lifecycle_evidence
                    WHERE workspace_id = ?1 AND source_kind = ?2 AND source_id = ?3
                    ORDER BY recorded_at DESC, evidence_id DESC
                    LIMIT ?4
                    "#,
                )
                .bind(&query.workspace_id.0)
                .bind(source_kind)
                .bind(source_id)
                .bind(limit)
                .fetch_all(&self.pool)
                .await?
            }
            (Some(source_kind), None) => {
                sqlx::query(
                    r#"
                    SELECT *
                    FROM executable_source_lifecycle_evidence
                    WHERE workspace_id = ?1 AND source_kind = ?2
                    ORDER BY recorded_at DESC, evidence_id DESC
                    LIMIT ?3
                    "#,
                )
                .bind(&query.workspace_id.0)
                .bind(source_kind)
                .bind(limit)
                .fetch_all(&self.pool)
                .await?
            }
            (None, Some(source_id)) => {
                sqlx::query(
                    r#"
                    SELECT *
                    FROM executable_source_lifecycle_evidence
                    WHERE workspace_id = ?1 AND source_id = ?2
                    ORDER BY recorded_at DESC, evidence_id DESC
                    LIMIT ?3
                    "#,
                )
                .bind(&query.workspace_id.0)
                .bind(source_id)
                .bind(limit)
                .fetch_all(&self.pool)
                .await?
            }
            (None, None) => {
                sqlx::query(
                    r#"
                    SELECT *
                    FROM executable_source_lifecycle_evidence
                    WHERE workspace_id = ?1
                    ORDER BY recorded_at DESC, evidence_id DESC
                    LIMIT ?2
                    "#,
                )
                .bind(&query.workspace_id.0)
                .bind(limit)
                .fetch_all(&self.pool)
                .await?
            }
        };

        rows.into_iter().map(map_lifecycle_evidence_row).collect()
    }
}

fn map_lifecycle_evidence_row(
    row: sqlx::sqlite::SqliteRow,
) -> Result<ExecutableSourceLifecycleEvidence> {
    Ok(ExecutableSourceLifecycleEvidence {
        evidence_id: row.get("evidence_id"),
        workspace_id: row.get("workspace_id"),
        source_kind: row.get("source_kind"),
        source_id: row.get("source_id"),
        tool_names: serde_json::from_str(row.get::<&str, _>("tool_names_json"))?,
        action: row.get("action"),
        previous_state: row.get("previous_state"),
        next_state: row.get("next_state"),
        reason_code: row.get("reason_code"),
        reason: row.get("reason"),
        operator_intent_id: row.get("operator_intent_id"),
        trust_state: row.get("trust_state"),
        credential_refs: serde_json::from_str(row.get::<&str, _>("credential_refs_json"))?,
        manifest_digest: row.get("manifest_digest"),
        tool_metadata_digest: row.get("tool_metadata_digest"),
        rollback_posture: row.get("rollback_posture"),
        next_action: row.get("next_action"),
        recorded_at: row.get("recorded_at"),
    })
}
