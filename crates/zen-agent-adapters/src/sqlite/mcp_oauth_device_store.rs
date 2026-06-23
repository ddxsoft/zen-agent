use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sqlx::Row;
use time::OffsetDateTime;
use zen_agent_domain::{
    McpOAuthDeviceAuthorizationJob, McpOAuthDeviceAuthorizationJobId,
    McpOAuthDeviceAuthorizationJobState, McpOAuthGrantPolicy, McpOAuthMetadata,
    McpOAuthMetadataInput, McpOAuthRegistration, McpOAuthRegistrationInput, McpOAuthTokenBinding,
    McpOAuthTokenBindingInput, McpServerId, WorkspaceId,
};
use zen_agent_ports::{
    McpOAuthDeviceAuthorizationStorePort, McpOAuthMetadataQuery, McpOAuthMetadataRecord,
};

use super::session_store::{format_timestamp, parse_timestamp};
use super::SqliteRuntimeStateStore;

#[async_trait]
impl McpOAuthDeviceAuthorizationStorePort for SqliteRuntimeStateStore {
    async fn upsert_oauth_metadata(&self, record: McpOAuthMetadataRecord) -> Result<()> {
        sqlx::query(
            r#"
            INSERT INTO mcp_oauth_metadata (
                workspace_id,
                server_id,
                issuer,
                client_id,
                scopes_json,
                audience,
                resource,
                config_digest,
                metadata_digest,
                authorization_endpoint,
                device_authorization_endpoint,
                token_endpoint,
                revocation_endpoint,
                updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
            ON CONFLICT(workspace_id, server_id) DO UPDATE SET
                issuer = excluded.issuer,
                client_id = excluded.client_id,
                scopes_json = excluded.scopes_json,
                audience = excluded.audience,
                resource = excluded.resource,
                config_digest = excluded.config_digest,
                metadata_digest = excluded.metadata_digest,
                authorization_endpoint = excluded.authorization_endpoint,
                device_authorization_endpoint = excluded.device_authorization_endpoint,
                token_endpoint = excluded.token_endpoint,
                revocation_endpoint = excluded.revocation_endpoint,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(&record.workspace_id.0)
        .bind(record.server_id.as_str())
        .bind(record.registration.issuer())
        .bind(record.registration.client_id())
        .bind(serde_json::to_string(record.registration.scopes())?)
        .bind(record.registration.audience())
        .bind(record.registration.resource())
        .bind(&record.config_digest)
        .bind(record.registration.metadata_digest())
        .bind(record.metadata.authorization_endpoint())
        .bind(record.metadata.device_authorization_endpoint())
        .bind(record.metadata.token_endpoint())
        .bind(record.metadata.revocation_endpoint())
        .bind(format_timestamp(record.updated_at)?)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn current_oauth_metadata(
        &self,
        query: &McpOAuthMetadataQuery,
    ) -> Result<Option<McpOAuthMetadataRecord>> {
        let row = sqlx::query(
            r#"
            SELECT *
            FROM mcp_oauth_metadata
            WHERE workspace_id = ?1
              AND server_id = ?2
              AND issuer = ?3
              AND client_id = ?4
              AND scopes_json = ?5
              AND (audience IS ?6 OR audience = ?6)
              AND (resource IS ?7 OR resource = ?7)
              AND config_digest = ?8
              AND metadata_digest = ?9
            "#,
        )
        .bind(&query.workspace_id.0)
        .bind(query.server_id.as_str())
        .bind(query.registration.issuer())
        .bind(query.registration.client_id())
        .bind(serde_json::to_string(query.registration.scopes())?)
        .bind(query.registration.audience())
        .bind(query.registration.resource())
        .bind(&query.config_digest)
        .bind(query.registration.metadata_digest())
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_metadata_row).transpose()
    }

    async fn current_oauth_metadata_for_server(
        &self,
        workspace_id: &WorkspaceId,
        server_id: &McpServerId,
        config_digest: &str,
    ) -> Result<Option<McpOAuthMetadataRecord>> {
        let row = sqlx::query(
            r#"
            SELECT *
            FROM mcp_oauth_metadata
            WHERE workspace_id = ?1
              AND server_id = ?2
              AND config_digest = ?3
            "#,
        )
        .bind(&workspace_id.0)
        .bind(server_id.as_str())
        .bind(config_digest)
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_metadata_row).transpose()
    }

    async fn upsert_device_authorization_job(
        &self,
        job: McpOAuthDeviceAuthorizationJob,
    ) -> Result<()> {
        sqlx::query(
            r#"
            UPDATE mcp_oauth_authorization_jobs
            SET state = 'expired',
                reason_code = 'mcp.authorization.device_superseded',
                updated_at = ?1
            WHERE workspace_id = ?2
              AND server_id = ?3
              AND state IN ('pending', 'slow_down')
            "#,
        )
        .bind(format_timestamp(job.updated_at)?)
        .bind(&job.workspace_id.0)
        .bind(job.server_id.as_str())
        .execute(&self.pool)
        .await?;

        sqlx::query(
            r#"
            INSERT INTO mcp_oauth_authorization_jobs (
                job_id,
                workspace_id,
                server_id,
                issuer,
                client_id,
                scopes_json,
                audience,
                config_digest,
                metadata_digest,
                state,
                verification_uri,
                expires_at,
                poll_interval_secs,
                reason_code,
                created_at,
                updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
            ON CONFLICT(job_id) DO UPDATE SET
                state = excluded.state,
                verification_uri = excluded.verification_uri,
                expires_at = excluded.expires_at,
                poll_interval_secs = excluded.poll_interval_secs,
                reason_code = excluded.reason_code,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(job.job_id.as_str())
        .bind(&job.workspace_id.0)
        .bind(job.server_id.as_str())
        .bind(&job.binding.issuer)
        .bind(&job.binding.client_id)
        .bind(serde_json::to_string(&job.binding.scopes)?)
        .bind(&job.binding.audience)
        .bind(&job.binding.config_digest)
        .bind(&job.binding.metadata_digest)
        .bind(format_job_state(job.state))
        .bind(&job.verification_uri)
        .bind(format_timestamp(job.expires_at)?)
        .bind(i64::try_from(job.poll_interval_secs)?)
        .bind(&job.reason_code)
        .bind(format_timestamp(job.created_at)?)
        .bind(format_timestamp(job.updated_at)?)
        .execute(&self.pool)
        .await?;

        Ok(())
    }

    async fn current_device_authorization_job(
        &self,
        workspace_id: &WorkspaceId,
        server_id: &McpServerId,
    ) -> Result<Option<McpOAuthDeviceAuthorizationJob>> {
        let row = sqlx::query(
            r#"
            SELECT *
            FROM mcp_oauth_authorization_jobs
            WHERE workspace_id = ?1
              AND server_id = ?2
              AND state IN ('pending', 'slow_down')
            ORDER BY updated_at DESC, job_id DESC
            LIMIT 1
            "#,
        )
        .bind(&workspace_id.0)
        .bind(server_id.as_str())
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_job_row).transpose()
    }

    async fn device_authorization_job_by_id(
        &self,
        job_id: &McpOAuthDeviceAuthorizationJobId,
    ) -> Result<Option<McpOAuthDeviceAuthorizationJob>> {
        let row = sqlx::query("SELECT * FROM mcp_oauth_authorization_jobs WHERE job_id = ?1")
            .bind(job_id.as_str())
            .fetch_optional(&self.pool)
            .await?;
        row.map(map_job_row).transpose()
    }

    async fn mark_device_authorization_job_state(
        &self,
        job_id: &McpOAuthDeviceAuthorizationJobId,
        state: McpOAuthDeviceAuthorizationJobState,
        reason_code: Option<String>,
        poll_interval_secs: Option<u64>,
        updated_at: OffsetDateTime,
    ) -> Result<()> {
        sqlx::query(
            r#"
            UPDATE mcp_oauth_authorization_jobs
            SET state = ?1,
                reason_code = ?2,
                poll_interval_secs = COALESCE(?3, poll_interval_secs),
                updated_at = ?4
            WHERE job_id = ?5
            "#,
        )
        .bind(format_job_state(state))
        .bind(reason_code)
        .bind(poll_interval_secs.map(i64::try_from).transpose()?)
        .bind(format_timestamp(updated_at)?)
        .bind(job_id.as_str())
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}

fn map_metadata_row(row: sqlx::sqlite::SqliteRow) -> Result<McpOAuthMetadataRecord> {
    let registration = McpOAuthRegistration::new(McpOAuthRegistrationInput {
        issuer: row.get("issuer"),
        client_id: row.get("client_id"),
        scopes: serde_json::from_str(row.get::<&str, _>("scopes_json"))?,
        audience: row.get("audience"),
        resource: row.get("resource"),
        grant_policy: McpOAuthGrantPolicy::DeviceAuthorization,
        metadata_digest: row.get("metadata_digest"),
    })?;
    let metadata = McpOAuthMetadata::new(McpOAuthMetadataInput {
        issuer: row.get("issuer"),
        authorization_endpoint: row.get("authorization_endpoint"),
        device_authorization_endpoint: row.get("device_authorization_endpoint"),
        token_endpoint: row.get("token_endpoint"),
        revocation_endpoint: row.get("revocation_endpoint"),
    })?;
    Ok(McpOAuthMetadataRecord {
        workspace_id: WorkspaceId(row.get("workspace_id")),
        server_id: McpServerId::new(row.get::<String, _>("server_id"))?,
        registration,
        config_digest: row.get("config_digest"),
        metadata,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    })
}

fn map_job_row(row: sqlx::sqlite::SqliteRow) -> Result<McpOAuthDeviceAuthorizationJob> {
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
    Ok(McpOAuthDeviceAuthorizationJob {
        job_id: McpOAuthDeviceAuthorizationJobId::new(row.get::<String, _>("job_id"))?,
        workspace_id: binding.workspace_id.clone(),
        server_id: binding.server_id.clone(),
        binding,
        state: parse_job_state(row.get::<&str, _>("state"))?,
        verification_uri: row.get("verification_uri"),
        expires_at: parse_timestamp(row.get::<&str, _>("expires_at"))?,
        poll_interval_secs: u64::try_from(row.get::<i64, _>("poll_interval_secs"))?,
        reason_code: row.get("reason_code"),
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    })
}

fn format_job_state(state: McpOAuthDeviceAuthorizationJobState) -> &'static str {
    match state {
        McpOAuthDeviceAuthorizationJobState::Pending => "pending",
        McpOAuthDeviceAuthorizationJobState::SlowDown => "slow_down",
        McpOAuthDeviceAuthorizationJobState::Authorized => "authorized",
        McpOAuthDeviceAuthorizationJobState::Denied => "denied",
        McpOAuthDeviceAuthorizationJobState::Expired => "expired",
    }
}

fn parse_job_state(value: &str) -> Result<McpOAuthDeviceAuthorizationJobState> {
    match value {
        "pending" => Ok(McpOAuthDeviceAuthorizationJobState::Pending),
        "slow_down" => Ok(McpOAuthDeviceAuthorizationJobState::SlowDown),
        "authorized" => Ok(McpOAuthDeviceAuthorizationJobState::Authorized),
        "denied" => Ok(McpOAuthDeviceAuthorizationJobState::Denied),
        "expired" => Ok(McpOAuthDeviceAuthorizationJobState::Expired),
        _ => Err(anyhow!(
            "unknown mcp oauth device authorization job state: {value}"
        )),
    }
}
