use anyhow::{anyhow, ensure, Result};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use sqlx::Row;
use time::OffsetDateTime;
use zen_agent_domain::{
    McpRegistryCandidate, McpRegistryCandidateId, McpRegistryCandidateInput,
    McpRegistryCandidateState, McpRegistryDraft, McpRegistryDraftInput, McpTransport,
};
use zen_agent_ports::McpRegistryStorePort;

use super::session_store::{format_timestamp, parse_timestamp};
use super::SqliteRuntimeStateStore;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CandidatePersistence {
    artifact_digest: Option<String>,
    publisher_key_id: String,
    registry_key_id: String,
    redaction_marker: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DraftPersistence {
    transport: McpTransport,
    endpoint_or_command: String,
    args: Vec<String>,
    allowed_tool_names: Vec<String>,
    trust_policy_digest: String,
    artifact_reference: String,
    oauth_registration_id: Option<String>,
    redaction_marker: String,
}

#[async_trait]
impl McpRegistryStorePort for SqliteRuntimeStateStore {
    async fn create_candidate(
        &self,
        candidate: McpRegistryCandidate,
    ) -> Result<McpRegistryCandidate> {
        let now = format_timestamp(OffsetDateTime::now_utc())?;
        let metadata = CandidatePersistence {
            artifact_digest: candidate.artifact_digest().map(ToOwned::to_owned),
            publisher_key_id: candidate.publisher_key_id().to_owned(),
            registry_key_id: candidate.registry_key_id().to_owned(),
            redaction_marker: "REDACTED".to_owned(),
        };
        sqlx::query(
            r#"
            INSERT INTO mcp_registry_candidates (
                candidate_id, registry_id, server_package_id, version, manifest_digest,
                artifact_digest, publisher_key_id, registry_key_id, state,
                redacted_metadata_json, created_at, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
            ON CONFLICT(candidate_id) DO NOTHING
            "#,
        )
        .bind(candidate.candidate_id().as_str())
        .bind(candidate.registry_id())
        .bind(candidate.server_package_id())
        .bind(candidate.version())
        .bind(candidate.manifest_digest())
        .bind(candidate.artifact_digest())
        .bind(candidate.publisher_key_id())
        .bind(candidate.registry_key_id())
        .bind(candidate.state().as_str())
        .bind(serde_json::to_string(&metadata)?)
        .bind(&now)
        .bind(&now)
        .execute(&self.pool)
        .await?;
        self.get_candidate(candidate.candidate_id())
            .await?
            .ok_or_else(|| anyhow!("MCP candidate missing after insert"))
    }

    async fn get_candidate(
        &self,
        candidate_id: &McpRegistryCandidateId,
    ) -> Result<Option<McpRegistryCandidate>> {
        let row = sqlx::query(
            "SELECT candidate_id, registry_id, server_package_id, version, manifest_digest, artifact_digest, publisher_key_id, registry_key_id, state, redacted_metadata_json FROM mcp_registry_candidates WHERE candidate_id = ?1",
        ).bind(candidate_id.as_str()).fetch_optional(&self.pool).await?;
        row.map(map_candidate_row).transpose()
    }

    async fn update_candidate(
        &self,
        candidate: McpRegistryCandidate,
    ) -> Result<McpRegistryCandidate> {
        sqlx::query("UPDATE mcp_registry_candidates SET state = ?1, updated_at = ?2 WHERE candidate_id = ?3")
            .bind(candidate.state().as_str())
            .bind(format_timestamp(OffsetDateTime::now_utc())?)
            .bind(candidate.candidate_id().as_str())
            .execute(&self.pool)
            .await?;
        self.get_candidate(candidate.candidate_id())
            .await?
            .ok_or_else(|| anyhow!("MCP candidate missing after update"))
    }

    async fn mark_superseded_candidates_stale(
        &self,
        candidate: &McpRegistryCandidate,
    ) -> Result<()> {
        sqlx::query("UPDATE mcp_registry_candidates SET state = 'stale', updated_at = ?1 WHERE registry_id = ?2 AND server_package_id = ?3 AND version = ?4 AND candidate_id <> ?5 AND state IN ('validated', 'approved')")
            .bind(format_timestamp(OffsetDateTime::now_utc())?)
            .bind(candidate.registry_id())
            .bind(candidate.server_package_id())
            .bind(candidate.version())
            .bind(candidate.candidate_id().as_str())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn save_draft(&self, draft: McpRegistryDraft) -> Result<McpRegistryDraft> {
        self.create_candidate(draft.candidate().clone()).await?;
        let now = format_timestamp(OffsetDateTime::now_utc())?;
        let persistence = DraftPersistence {
            transport: draft.transport(),
            endpoint_or_command: draft.endpoint_or_command().to_owned(),
            args: draft.args().to_vec(),
            allowed_tool_names: draft.allowed_tool_names().to_vec(),
            trust_policy_digest: draft.trust_policy_digest().to_owned(),
            artifact_reference: draft.artifact_reference().to_owned(),
            oauth_registration_id: draft.oauth_registration_id().map(ToOwned::to_owned),
            redaction_marker: "REDACTED".to_owned(),
        };
        sqlx::query(
            "INSERT INTO mcp_registry_drafts (draft_digest, candidate_id, state, redacted_draft_json, created_at, expires_at) VALUES (?1, ?2, 'REVIEWED', ?3, ?4, ?5) ON CONFLICT(draft_digest) DO NOTHING",
        ).bind(draft.digest()).bind(draft.candidate().candidate_id().as_str())
         .bind(serde_json::to_string(&persistence)?).bind(&now)
         .bind(draft.expires_at().map(format_timestamp).transpose()?)
         .execute(&self.pool).await?;
        self.get_draft(draft.candidate().candidate_id(), draft.digest())
            .await?
            .ok_or_else(|| anyhow!("MCP draft missing after insert"))
    }

    async fn get_draft(
        &self,
        candidate_id: &McpRegistryCandidateId,
        draft_digest: &str,
    ) -> Result<Option<McpRegistryDraft>> {
        let row = sqlx::query("SELECT redacted_draft_json, expires_at FROM mcp_registry_drafts WHERE candidate_id = ?1 AND draft_digest = ?2")
            .bind(candidate_id.as_str()).bind(draft_digest).fetch_optional(&self.pool).await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let candidate = self
            .get_candidate(candidate_id)
            .await?
            .ok_or_else(|| anyhow!("MCP draft references a missing candidate"))?;
        let persistence: DraftPersistence =
            serde_json::from_str(row.get::<&str, _>("redacted_draft_json"))?;
        let expires_at = row
            .get::<Option<String>, _>("expires_at")
            .as_deref()
            .map(parse_timestamp)
            .transpose()?;
        let draft = McpRegistryDraft::new(McpRegistryDraftInput {
            candidate,
            transport: persistence.transport,
            endpoint_or_command: persistence.endpoint_or_command,
            args: persistence.args,
            allowed_tool_names: persistence.allowed_tool_names,
            trust_policy_digest: persistence.trust_policy_digest,
            artifact_reference: persistence.artifact_reference,
            oauth_registration_id: persistence.oauth_registration_id,
            expires_at,
        })?;
        ensure!(
            draft.digest() == draft_digest,
            "persisted MCP draft digest mismatch"
        );
        Ok(Some(draft))
    }
}

fn map_candidate_row(row: sqlx::sqlite::SqliteRow) -> Result<McpRegistryCandidate> {
    let state = match row.get::<&str, _>("state") {
        "validated" => McpRegistryCandidateState::Validated,
        "approved" => McpRegistryCandidateState::Approved,
        "revoked" => McpRegistryCandidateState::Revoked,
        "stale" => McpRegistryCandidateState::Stale,
        "disabled" => McpRegistryCandidateState::Disabled,
        other => return Err(anyhow!("unknown MCP candidate state: {other}")),
    };
    let metadata: CandidatePersistence =
        serde_json::from_str(row.get::<&str, _>("redacted_metadata_json"))?;
    let candidate = McpRegistryCandidate::new(McpRegistryCandidateInput {
        registry_id: row.get("registry_id"),
        server_package_id: row.get("server_package_id"),
        version: row.get("version"),
        manifest_digest: row.get("manifest_digest"),
        artifact_digest: metadata.artifact_digest,
        publisher_key_id: metadata.publisher_key_id,
        registry_key_id: metadata.registry_key_id,
        state,
    })?;
    ensure!(
        candidate.candidate_id().as_str() == row.get::<&str, _>("candidate_id"),
        "persisted MCP candidate identity mismatch"
    );
    Ok(candidate)
}
