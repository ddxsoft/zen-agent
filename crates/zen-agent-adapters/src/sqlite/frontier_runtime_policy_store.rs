use anyhow::Result;
use async_trait::async_trait;
use sha2::{Digest, Sha256};
use sqlx::Row;
use time::OffsetDateTime;
use zen_agent_ports::{
    WorkspaceFrontierRuntimePolicyEnvelope, WorkspaceFrontierRuntimePolicyOverrideRecord,
    WorkspaceFrontierRuntimePolicyStorePort,
};

use super::session_store::{format_timestamp, parse_timestamp};
use super::SqliteRuntimeStateStore;

const MALFORMED_OVERRIDE_REASON: &str = "malformed_workspace_override";

#[async_trait]
impl WorkspaceFrontierRuntimePolicyStorePort for SqliteRuntimeStateStore {
    async fn upsert_workspace_frontier_runtime_policy_override(
        &self,
        workspace_id: String,
        override_policy: zen_agent_domain::FrontierRuntimePolicyOverride,
        rollback_owner_note: String,
        updated_at: OffsetDateTime,
    ) -> Result<WorkspaceFrontierRuntimePolicyOverrideRecord> {
        let override_json = serde_json::to_string(&override_policy)?;
        let policy_digest = frontier_policy_digest(&override_json);
        sqlx::query(
            r#"
            INSERT INTO workspace_frontier_runtime_policy_overrides (
                workspace_id, override_json, policy_digest, rollback_owner_note, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5)
            ON CONFLICT(workspace_id) DO UPDATE SET
                override_json = excluded.override_json,
                policy_digest = excluded.policy_digest,
                rollback_owner_note = excluded.rollback_owner_note,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(&workspace_id)
        .bind(&override_json)
        .bind(&policy_digest)
        .bind(&rollback_owner_note)
        .bind(format_timestamp(updated_at)?)
        .execute(&self.pool)
        .await?;

        Ok(WorkspaceFrontierRuntimePolicyOverrideRecord {
            workspace_id,
            override_policy,
            policy_digest,
            rollback_owner_note,
            updated_at,
        })
    }

    async fn get_workspace_frontier_runtime_policy_override(
        &self,
        workspace_id: &str,
    ) -> Result<Option<WorkspaceFrontierRuntimePolicyEnvelope>> {
        let row = sqlx::query(
            r#"
            SELECT workspace_id, override_json, policy_digest, rollback_owner_note, updated_at
            FROM workspace_frontier_runtime_policy_overrides
            WHERE workspace_id = ?1
            "#,
        )
        .bind(workspace_id)
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_frontier_policy_row).transpose()
    }

    async fn clear_workspace_frontier_runtime_policy_override(
        &self,
        workspace_id: &str,
    ) -> Result<()> {
        sqlx::query(
            "DELETE FROM workspace_frontier_runtime_policy_overrides WHERE workspace_id = ?1",
        )
        .bind(workspace_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}

fn map_frontier_policy_row(
    row: sqlx::sqlite::SqliteRow,
) -> Result<WorkspaceFrontierRuntimePolicyEnvelope> {
    let workspace_id = row.get::<String, _>("workspace_id");
    let override_json = row.get::<String, _>("override_json");
    let policy_digest = row.get::<String, _>("policy_digest");
    match serde_json::from_str(&override_json) {
        Ok(override_policy) => Ok(WorkspaceFrontierRuntimePolicyEnvelope::Decoded(
            WorkspaceFrontierRuntimePolicyOverrideRecord {
                workspace_id,
                override_policy,
                policy_digest,
                rollback_owner_note: row.get("rollback_owner_note"),
                updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
            },
        )),
        Err(_) => Ok(WorkspaceFrontierRuntimePolicyEnvelope::Malformed {
            workspace_id,
            policy_digest,
            reason_code: MALFORMED_OVERRIDE_REASON.to_owned(),
        }),
    }
}

fn frontier_policy_digest(override_json: &str) -> String {
    format!("sha256:{:x}", Sha256::digest(override_json.as_bytes()))
}
