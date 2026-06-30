use anyhow::Result;
use async_trait::async_trait;
use sha2::{Digest, Sha256};
use sqlx::Row;
use time::OffsetDateTime;
use zen_agent_ports::{WorkspaceReductionPolicyOverrideRecord, WorkspaceReductionPolicyStorePort};

use super::session_store::{format_timestamp, parse_timestamp};
use super::SqliteRuntimeStateStore;

#[async_trait]
impl WorkspaceReductionPolicyStorePort for SqliteRuntimeStateStore {
    async fn upsert_workspace_reduction_policy_override(
        &self,
        workspace_id: String,
        override_policy: zen_agent_domain::ContextReductionPolicyOverride,
        rollback_owner_note: String,
        updated_at: OffsetDateTime,
    ) -> Result<WorkspaceReductionPolicyOverrideRecord> {
        let override_json = serde_json::to_string(&override_policy)?;
        let policy_digest = workspace_reduction_policy_digest(&override_json);
        sqlx::query(
            r#"
            INSERT INTO workspace_reduction_policy_overrides (
                workspace_id,
                override_json,
                policy_digest,
                rollback_owner_note,
                updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5)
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

        Ok(WorkspaceReductionPolicyOverrideRecord {
            workspace_id,
            override_policy,
            policy_digest,
            rollback_owner_note,
            updated_at,
        })
    }

    async fn get_workspace_reduction_policy_override(
        &self,
        workspace_id: &str,
    ) -> Result<Option<WorkspaceReductionPolicyOverrideRecord>> {
        let row = sqlx::query(
            r#"
            SELECT workspace_id,
                   override_json,
                   policy_digest,
                   rollback_owner_note,
                   updated_at
            FROM workspace_reduction_policy_overrides
            WHERE workspace_id = ?1
            "#,
        )
        .bind(workspace_id)
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_workspace_reduction_policy_row).transpose()
    }

    async fn clear_workspace_reduction_policy_override(&self, workspace_id: &str) -> Result<()> {
        sqlx::query("DELETE FROM workspace_reduction_policy_overrides WHERE workspace_id = ?1")
            .bind(workspace_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}

fn map_workspace_reduction_policy_row(
    row: sqlx::sqlite::SqliteRow,
) -> Result<WorkspaceReductionPolicyOverrideRecord> {
    let override_json = row.get::<String, _>("override_json");
    Ok(WorkspaceReductionPolicyOverrideRecord {
        workspace_id: row.get("workspace_id"),
        override_policy: serde_json::from_str(&override_json)?,
        policy_digest: row.get("policy_digest"),
        rollback_owner_note: row.get("rollback_owner_note"),
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    })
}

fn workspace_reduction_policy_digest(override_json: &str) -> String {
    format!("sha256:{:x}", Sha256::digest(override_json.as_bytes()))
}
