use anyhow::Result;
use async_trait::async_trait;
use sqlx::Row;
use zen_agent_domain::{McpServerCheckEvidence, McpServerEnabledOverride, WorkspaceId};
use zen_agent_ports::McpOperatorStorePort;

use super::SqliteRuntimeStateStore;

#[async_trait]
impl McpOperatorStorePort for SqliteRuntimeStateStore {
    async fn get_mcp_server_enabled_override(
        &self,
        workspace_id: &WorkspaceId,
        server_id: &str,
    ) -> Result<Option<McpServerEnabledOverride>> {
        let row = sqlx::query(
            r#"
            SELECT workspace_id, server_id, enabled, disabled_reason, updated_at
            FROM mcp_server_state_overrides
            WHERE workspace_id = ?1 AND server_id = ?2
            "#,
        )
        .bind(&workspace_id.0)
        .bind(server_id)
        .fetch_optional(&self.pool)
        .await?;

        Ok(row.map(map_enabled_override_row))
    }

    async fn set_mcp_server_enabled_override(
        &self,
        override_record: McpServerEnabledOverride,
    ) -> Result<()> {
        sqlx::query(
            r#"
            INSERT INTO mcp_server_state_overrides (
                workspace_id,
                server_id,
                enabled,
                disabled_reason,
                updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5)
            ON CONFLICT(workspace_id, server_id) DO UPDATE SET
                enabled = excluded.enabled,
                disabled_reason = excluded.disabled_reason,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(override_record.workspace_id)
        .bind(override_record.server_id)
        .bind(if override_record.enabled {
            1_i64
        } else {
            0_i64
        })
        .bind(override_record.disabled_reason)
        .bind(override_record.updated_at)
        .execute(&self.pool)
        .await?;

        Ok(())
    }

    async fn record_mcp_server_check_evidence(
        &self,
        evidence: McpServerCheckEvidence,
    ) -> Result<()> {
        sqlx::query(
            r#"
            INSERT INTO mcp_server_check_evidence (
                evidence_id,
                workspace_id,
                server_id,
                config_digest,
                runtime_state,
                reason_code,
                message,
                credential_refs_json,
                trust_state,
                startup_result,
                timeout_ms,
                tool_count,
                resource_count,
                degraded_resource_count,
                degraded_tool_count,
                transport,
                endpoint_summary,
                network_egress_posture,
                tls_policy,
                response_byte_bound,
                transport_error_category,
                redaction_marker,
                checked_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23)
            "#,
        )
        .bind(evidence.evidence_id)
        .bind(evidence.workspace_id)
        .bind(evidence.server_id)
        .bind(evidence.config_digest)
        .bind(evidence.runtime_state)
        .bind(evidence.reason_code)
        .bind(evidence.message)
        .bind(serde_json::to_string(&evidence.credential_refs)?)
        .bind(evidence.trust_state)
        .bind(evidence.startup_result)
        .bind(evidence.timeout_ms as i64)
        .bind(evidence.tool_count as i64)
        .bind(evidence.resource_count as i64)
        .bind(evidence.degraded_resource_count as i64)
        .bind(evidence.degraded_tool_count as i64)
        .bind(evidence.transport)
        .bind(evidence.endpoint_summary)
        .bind(evidence.network_egress_posture)
        .bind(evidence.tls_policy)
        .bind(evidence.response_byte_bound as i64)
        .bind(evidence.transport_error_category)
        .bind(evidence.redaction_marker)
        .bind(evidence.checked_at)
        .execute(&self.pool)
        .await?;

        Ok(())
    }

    async fn latest_mcp_server_check_evidence(
        &self,
        workspace_id: &WorkspaceId,
        server_id: &str,
    ) -> Result<Option<McpServerCheckEvidence>> {
        let row = sqlx::query(
            r#"
            SELECT
                evidence_id,
                workspace_id,
                server_id,
                config_digest,
                runtime_state,
                reason_code,
                message,
                credential_refs_json,
                trust_state,
                startup_result,
                timeout_ms,
                tool_count,
                resource_count,
                degraded_resource_count,
                degraded_tool_count,
                transport,
                endpoint_summary,
                network_egress_posture,
                tls_policy,
                response_byte_bound,
                transport_error_category,
                redaction_marker,
                checked_at
            FROM mcp_server_check_evidence
            WHERE workspace_id = ?1 AND server_id = ?2
            ORDER BY checked_at DESC, evidence_id DESC
            LIMIT 1
            "#,
        )
        .bind(&workspace_id.0)
        .bind(server_id)
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_check_evidence_row).transpose()
    }
}

fn map_enabled_override_row(row: sqlx::sqlite::SqliteRow) -> McpServerEnabledOverride {
    McpServerEnabledOverride {
        workspace_id: row.get("workspace_id"),
        server_id: row.get("server_id"),
        enabled: row.get::<i64, _>("enabled") != 0,
        disabled_reason: row.get("disabled_reason"),
        updated_at: row.get("updated_at"),
    }
}

fn map_check_evidence_row(row: sqlx::sqlite::SqliteRow) -> Result<McpServerCheckEvidence> {
    Ok(McpServerCheckEvidence {
        evidence_id: row.get("evidence_id"),
        workspace_id: row.get("workspace_id"),
        server_id: row.get("server_id"),
        config_digest: row.get("config_digest"),
        runtime_state: row.get("runtime_state"),
        reason_code: row.get("reason_code"),
        message: row.get("message"),
        credential_refs: serde_json::from_str(row.get::<&str, _>("credential_refs_json"))?,
        trust_state: row.get("trust_state"),
        startup_result: row.get("startup_result"),
        timeout_ms: row.get::<i64, _>("timeout_ms") as u64,
        tool_count: row.get::<i64, _>("tool_count") as u32,
        resource_count: row.get::<i64, _>("resource_count") as u32,
        degraded_resource_count: row.get::<i64, _>("degraded_resource_count") as u32,
        degraded_tool_count: row.get::<i64, _>("degraded_tool_count") as u32,
        transport: row.get("transport"),
        endpoint_summary: row.get("endpoint_summary"),
        network_egress_posture: row.get("network_egress_posture"),
        tls_policy: row.get("tls_policy"),
        response_byte_bound: row.get::<i64, _>("response_byte_bound") as u64,
        transport_error_category: row.get("transport_error_category"),
        redaction_marker: row.get("redaction_marker"),
        checked_at: row.get("checked_at"),
        runtime_resolution: None,
    })
}
