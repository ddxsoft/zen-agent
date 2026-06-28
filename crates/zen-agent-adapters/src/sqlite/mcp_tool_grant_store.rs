use anyhow::Result;
use async_trait::async_trait;
use sqlx::Row;
use zen_agent_domain::{McpServerId, McpToolGrant};
use zen_agent_ports::McpToolGrantStorePort;

use super::SqliteRuntimeStateStore;

#[async_trait]
impl McpToolGrantStorePort for SqliteRuntimeStateStore {
    async fn upsert_mcp_tool_grant(&self, grant: McpToolGrant) -> Result<()> {
        let grant_json = serde_json::to_string(&grant)?;
        sqlx::query(
            r#"
            INSERT INTO mcp_tool_grants(server_id, normalized_tool_name, grant_json, updated_at)
            VALUES (?1, ?2, ?3, ?4)
            ON CONFLICT(server_id, normalized_tool_name) DO UPDATE SET
                grant_json = excluded.grant_json,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(grant.server_id().as_str())
        .bind(grant.normalized_tool_name())
        .bind(grant_json)
        .bind(
            time::OffsetDateTime::now_utc()
                .format(&time::format_description::well_known::Rfc3339)?,
        )
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn get_mcp_tool_grant(
        &self,
        server_id: &McpServerId,
        normalized_tool_name: &str,
    ) -> Result<Option<McpToolGrant>> {
        let row = sqlx::query(
            "SELECT grant_json FROM mcp_tool_grants WHERE server_id = ?1 AND normalized_tool_name = ?2",
        )
        .bind(server_id.as_str())
        .bind(normalized_tool_name)
        .fetch_optional(&self.pool)
        .await?;
        row.map(|row| serde_json::from_str(row.get::<&str, _>("grant_json")).map_err(Into::into))
            .transpose()
    }
}
