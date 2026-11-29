use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sqlx::Row;
use zen_agent_domain::{SkillPackageRuntimeState, SkillPackageStateRecord, WorkspaceId};
use zen_agent_ports::SkillPackageStateStorePort;

use super::session_store::{format_timestamp, parse_timestamp};
use super::SqliteRuntimeStateStore;

#[async_trait]
impl SkillPackageStateStorePort for SqliteRuntimeStateStore {
    async fn get_skill_package_state(
        &self,
        workspace_id: &WorkspaceId,
        skill_name: &str,
    ) -> Result<Option<SkillPackageStateRecord>> {
        let row = sqlx::query(
            r#"
            SELECT workspace_id, skill_name, runtime_state, disabled_reason, updated_at
            FROM skill_package_states
            WHERE workspace_id = ?1 AND skill_name = ?2
            "#,
        )
        .bind(&workspace_id.0)
        .bind(skill_name)
        .fetch_optional(&self.read_pool)
        .await?;

        row.map(map_skill_package_state_row).transpose()
    }

    async fn upsert_skill_package_state(&self, record: SkillPackageStateRecord) -> Result<()> {
        sqlx::query(
            r#"
            INSERT INTO skill_package_states (
                workspace_id,
                skill_name,
                runtime_state,
                disabled_reason,
                updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5)
            ON CONFLICT(workspace_id, skill_name) DO UPDATE SET
                runtime_state = excluded.runtime_state,
                disabled_reason = excluded.disabled_reason,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(record.workspace_id.0)
        .bind(record.skill_name)
        .bind(format_runtime_state(&record.runtime_state))
        .bind(record.disabled_reason)
        .bind(format_timestamp(record.updated_at)?)
        .execute(&self.pool)
        .await?;

        Ok(())
    }

    async fn list_skill_package_states(
        &self,
        workspace_id: &WorkspaceId,
    ) -> Result<Vec<SkillPackageStateRecord>> {
        let rows = sqlx::query(
            r#"
            SELECT workspace_id, skill_name, runtime_state, disabled_reason, updated_at
            FROM skill_package_states
            WHERE workspace_id = ?1
            ORDER BY skill_name ASC
            "#,
        )
        .bind(&workspace_id.0)
        .fetch_all(&self.read_pool)
        .await?;

        rows.into_iter().map(map_skill_package_state_row).collect()
    }

    async fn list_disabled_skill_names(&self, workspace_id: &WorkspaceId) -> Result<Vec<String>> {
        let rows = sqlx::query(
            r#"
            SELECT skill_name
            FROM skill_package_states
            WHERE workspace_id = ?1 AND runtime_state = 'disabled'
            ORDER BY skill_name ASC
            "#,
        )
        .bind(&workspace_id.0)
        .fetch_all(&self.read_pool)
        .await?;

        Ok(rows
            .into_iter()
            .map(|row| row.get::<String, _>("skill_name"))
            .collect())
    }
}

fn map_skill_package_state_row(row: sqlx::sqlite::SqliteRow) -> Result<SkillPackageStateRecord> {
    Ok(SkillPackageStateRecord {
        workspace_id: WorkspaceId(row.get("workspace_id")),
        skill_name: row.get("skill_name"),
        runtime_state: parse_runtime_state(row.get::<&str, _>("runtime_state"))?,
        disabled_reason: row.get("disabled_reason"),
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    })
}

fn format_runtime_state(state: &SkillPackageRuntimeState) -> &'static str {
    match state {
        SkillPackageRuntimeState::Enabled => "enabled",
        SkillPackageRuntimeState::Disabled => "disabled",
    }
}

fn parse_runtime_state(value: &str) -> Result<SkillPackageRuntimeState> {
    match value {
        "enabled" => Ok(SkillPackageRuntimeState::Enabled),
        "disabled" => Ok(SkillPackageRuntimeState::Disabled),
        _ => Err(anyhow!("unknown skill package runtime_state: {value}")),
    }
}
