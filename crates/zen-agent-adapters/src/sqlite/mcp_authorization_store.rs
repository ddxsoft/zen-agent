use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sqlx::Row;
use time::OffsetDateTime;
use zen_agent_domain::{
    McpAuthorizationState, McpOAuthAuthorizationRecord, McpOAuthTokenBinding,
    McpOAuthTokenBindingInput, McpServerId, WorkspaceId,
};
use zen_agent_ports::McpAuthorizationStorePort;

use super::session_store::{format_timestamp, parse_timestamp};
use super::SqliteRuntimeStateStore;

#[async_trait]
impl McpAuthorizationStorePort for SqliteRuntimeStateStore {
    async fn upsert_authorization(&self, record: McpOAuthAuthorizationRecord) -> Result<()> {
        sqlx::query(
            r#"
            INSERT INTO mcp_oauth_authorizations (
                workspace_id,
                server_id,
                issuer,
                client_id,
                scopes_json,
                audience,
                config_digest,
                metadata_digest,
                state,
                created_at,
                expires_at,
                reason_code,
                updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
            ON CONFLICT(workspace_id, server_id) DO UPDATE SET
                issuer = excluded.issuer,
                client_id = excluded.client_id,
                scopes_json = excluded.scopes_json,
                audience = excluded.audience,
                config_digest = excluded.config_digest,
                metadata_digest = excluded.metadata_digest,
                state = excluded.state,
                created_at = excluded.created_at,
                expires_at = excluded.expires_at,
                reason_code = excluded.reason_code,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(&record.binding.workspace_id.0)
        .bind(record.binding.server_id.as_str())
        .bind(&record.binding.issuer)
        .bind(&record.binding.client_id)
        .bind(serde_json::to_string(&record.binding.scopes)?)
        .bind(&record.binding.audience)
        .bind(&record.binding.config_digest)
        .bind(&record.binding.metadata_digest)
        .bind(record.state.as_str())
        .bind(format_timestamp(record.created_at)?)
        .bind(format_optional_timestamp(record.expires_at)?)
        .bind(&record.reason_code)
        .bind(format_timestamp(record.updated_at)?)
        .execute(&self.pool)
        .await?;

        Ok(())
    }

    async fn current_authorization(
        &self,
        binding: &McpOAuthTokenBinding,
    ) -> Result<Option<McpOAuthAuthorizationRecord>> {
        let row = sqlx::query(
            r#"
            SELECT
                workspace_id,
                server_id,
                issuer,
                client_id,
                scopes_json,
                audience,
                config_digest,
                metadata_digest,
                state,
                created_at,
                expires_at,
                reason_code,
                updated_at
            FROM mcp_oauth_authorizations
            WHERE workspace_id = ?1
              AND server_id = ?2
              AND issuer = ?3
              AND client_id = ?4
              AND scopes_json = ?5
              AND (audience IS ?6 OR audience = ?6)
              AND config_digest = ?7
              AND metadata_digest = ?8
            "#,
        )
        .bind(&binding.workspace_id.0)
        .bind(binding.server_id.as_str())
        .bind(&binding.issuer)
        .bind(&binding.client_id)
        .bind(serde_json::to_string(&binding.scopes)?)
        .bind(&binding.audience)
        .bind(&binding.config_digest)
        .bind(&binding.metadata_digest)
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_authorization_row).transpose()
    }

    async fn mark_authorization_state(
        &self,
        binding: &McpOAuthTokenBinding,
        state: McpAuthorizationState,
        reason_code: Option<String>,
        updated_at: OffsetDateTime,
    ) -> Result<()> {
        sqlx::query(
            r#"
            UPDATE mcp_oauth_authorizations
            SET state = ?1,
                reason_code = ?2,
                updated_at = ?3
            WHERE workspace_id = ?4
              AND server_id = ?5
              AND issuer = ?6
              AND client_id = ?7
              AND scopes_json = ?8
              AND (audience IS ?9 OR audience = ?9)
              AND config_digest = ?10
              AND metadata_digest = ?11
            "#,
        )
        .bind(state.as_str())
        .bind(reason_code)
        .bind(format_timestamp(updated_at)?)
        .bind(&binding.workspace_id.0)
        .bind(binding.server_id.as_str())
        .bind(&binding.issuer)
        .bind(&binding.client_id)
        .bind(serde_json::to_string(&binding.scopes)?)
        .bind(&binding.audience)
        .bind(&binding.config_digest)
        .bind(&binding.metadata_digest)
        .execute(&self.pool)
        .await?;

        Ok(())
    }
}

fn map_authorization_row(row: sqlx::sqlite::SqliteRow) -> Result<McpOAuthAuthorizationRecord> {
    let binding = McpOAuthTokenBinding::new(McpOAuthTokenBindingInput {
        workspace_id: WorkspaceId(row.get("workspace_id")),
        server_id: McpServerId::new(row.get::<String, _>("server_id"))?,
        issuer: row.get("issuer"),
        client_id: row.get("client_id"),
        scopes: serde_json::from_str(row.get::<&str, _>("scopes_json"))?,
        audience: row.get("audience"),
        config_digest: row.get("config_digest"),
        metadata_digest: row.get("metadata_digest"),
    })?;
    Ok(McpOAuthAuthorizationRecord {
        binding,
        state: parse_authorization_state(row.get::<&str, _>("state"))?,
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        expires_at: parse_optional_timestamp(row.get("expires_at"))?,
        reason_code: row.get("reason_code"),
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    })
}

fn parse_authorization_state(value: &str) -> Result<McpAuthorizationState> {
    match value {
        "authorization_required" => Ok(McpAuthorizationState::AuthorizationRequired),
        "authorized" => Ok(McpAuthorizationState::Authorized),
        "refresh_required" => Ok(McpAuthorizationState::RefreshRequired),
        "device_pending" => Ok(McpAuthorizationState::DevicePending),
        "expired" => Ok(McpAuthorizationState::Expired),
        "denied" => Ok(McpAuthorizationState::Denied),
        "revoked" => Ok(McpAuthorizationState::Revoked),
        "stale" => Ok(McpAuthorizationState::Stale),
        "failed" => Ok(McpAuthorizationState::Failed),
        _ => Err(anyhow!("unknown mcp oauth authorization state: {value}")),
    }
}

fn format_optional_timestamp(value: Option<OffsetDateTime>) -> Result<Option<String>> {
    value.map(format_timestamp).transpose()
}

fn parse_optional_timestamp(value: Option<String>) -> Result<Option<OffsetDateTime>> {
    value.as_deref().map(parse_timestamp).transpose()
}
