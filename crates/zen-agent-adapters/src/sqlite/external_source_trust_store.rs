use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sqlx::Row;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    CredentialScope, ExternalSourceId, ExternalSourceKind, ExternalSourceTrustPolicy,
    ExternalSourceTrustPolicyId, ExternalSourceTrustReadinessState, SecretInjectionMode,
    SourceDiagnosticsVisibility, SourceTransport, ToolPermissionLevel, TrustApprovalRequirement,
};
use zen_agent_ports::{ExternalSourceTrustPolicyQuery, ExternalSourceTrustPolicyStorePort};

use super::session_store::{format_timestamp, parse_timestamp};
use super::SqliteRuntimeStateStore;

#[async_trait]
impl ExternalSourceTrustPolicyStorePort for SqliteRuntimeStateStore {
    async fn upsert_trust_policy(
        &self,
        policy: ExternalSourceTrustPolicy,
    ) -> Result<ExternalSourceTrustPolicy> {
        policy.validate()?;
        let existing = sqlx::query(
            r#"
            SELECT created_at
            FROM external_source_trust_policies
            WHERE source_kind = ?1 AND source_id = ?2
            "#,
        )
        .bind(policy.source_kind.as_str())
        .bind(policy.source_id.as_str())
        .fetch_optional(&self.pool)
        .await?;
        let created_at = existing
            .as_ref()
            .map(|row| row.get::<&str, _>("created_at").to_owned())
            .unwrap_or(format_timestamp(policy.created_at)?);
        let now = OffsetDateTime::now_utc();

        sqlx::query(
            r#"
            INSERT INTO external_source_trust_policies (
                policy_id,
                source_kind,
                source_id,
                allowed_credential_scopes_json,
                allowed_tool_permission_levels_json,
                allowed_transports_json,
                allow_network_egress,
                allow_local_process,
                secret_injection_mode,
                diagnostics_visibility,
                approval_requirement_override,
                redaction_policy_ref,
                readiness_state,
                created_at,
                updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
            ON CONFLICT(source_kind, source_id) DO UPDATE SET
                policy_id = excluded.policy_id,
                allowed_credential_scopes_json = excluded.allowed_credential_scopes_json,
                allowed_tool_permission_levels_json = excluded.allowed_tool_permission_levels_json,
                allowed_transports_json = excluded.allowed_transports_json,
                allow_network_egress = excluded.allow_network_egress,
                allow_local_process = excluded.allow_local_process,
                secret_injection_mode = excluded.secret_injection_mode,
                diagnostics_visibility = excluded.diagnostics_visibility,
                approval_requirement_override = excluded.approval_requirement_override,
                redaction_policy_ref = excluded.redaction_policy_ref,
                readiness_state = excluded.readiness_state,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(policy.policy_id.0.to_string())
        .bind(policy.source_kind.as_str())
        .bind(policy.source_id.as_str())
        .bind(serde_json::to_string(
            &policy
                .allowed_credential_scopes
                .iter()
                .map(|scope| scope.as_str())
                .collect::<Vec<_>>(),
        )?)
        .bind(serde_json::to_string(
            &policy
                .allowed_tool_permission_levels
                .iter()
                .map(ToolPermissionLevel::as_str)
                .collect::<Vec<_>>(),
        )?)
        .bind(serde_json::to_string(
            &policy
                .allowed_transports
                .iter()
                .map(|transport| transport.as_str())
                .collect::<Vec<_>>(),
        )?)
        .bind(if policy.allow_network_egress {
            1_i64
        } else {
            0_i64
        })
        .bind(if policy.allow_local_process {
            1_i64
        } else {
            0_i64
        })
        .bind(policy.secret_injection_mode.as_str())
        .bind(policy.diagnostics_visibility.as_str())
        .bind(
            policy
                .approval_requirement_override
                .map(|requirement| requirement.as_str().to_owned()),
        )
        .bind(policy.redaction_policy_ref.clone())
        .bind(policy.readiness_state.as_str())
        .bind(created_at)
        .bind(format_timestamp(now)?)
        .execute(&self.pool)
        .await?;

        self.get_trust_policy_for_source(policy.source_kind, &policy.source_id)
            .await?
            .ok_or_else(|| anyhow!("external source trust policy missing after upsert"))
    }

    async fn list_trust_policies(
        &self,
        query: ExternalSourceTrustPolicyQuery,
    ) -> Result<Vec<ExternalSourceTrustPolicy>> {
        let rows = if let Some(source_kind) = query.source_kind {
            sqlx::query(
                r#"
                SELECT policy_id, source_kind, source_id, allowed_credential_scopes_json,
                       allowed_tool_permission_levels_json, allowed_transports_json,
                       allow_network_egress, allow_local_process, secret_injection_mode,
                       diagnostics_visibility, approval_requirement_override,
                       redaction_policy_ref, readiness_state, created_at, updated_at
                FROM external_source_trust_policies
                WHERE source_kind = ?1
                ORDER BY source_kind ASC, source_id ASC
                "#,
            )
            .bind(source_kind.as_str())
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query(
                r#"
                SELECT policy_id, source_kind, source_id, allowed_credential_scopes_json,
                       allowed_tool_permission_levels_json, allowed_transports_json,
                       allow_network_egress, allow_local_process, secret_injection_mode,
                       diagnostics_visibility, approval_requirement_override,
                       redaction_policy_ref, readiness_state, created_at, updated_at
                FROM external_source_trust_policies
                ORDER BY source_kind ASC, source_id ASC
                "#,
            )
            .fetch_all(&self.pool)
            .await?
        };

        rows.into_iter().map(map_trust_policy_row).collect()
    }

    async fn get_trust_policy_for_source(
        &self,
        source_kind: ExternalSourceKind,
        source_id: &ExternalSourceId,
    ) -> Result<Option<ExternalSourceTrustPolicy>> {
        let row = sqlx::query(
            r#"
            SELECT policy_id, source_kind, source_id, allowed_credential_scopes_json,
                   allowed_tool_permission_levels_json, allowed_transports_json,
                   allow_network_egress, allow_local_process, secret_injection_mode,
                   diagnostics_visibility, approval_requirement_override,
                   redaction_policy_ref, readiness_state, created_at, updated_at
            FROM external_source_trust_policies
            WHERE source_kind = ?1 AND source_id = ?2
            "#,
        )
        .bind(source_kind.as_str())
        .bind(source_id.as_str())
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_trust_policy_row).transpose()
    }
}

fn map_trust_policy_row(row: sqlx::sqlite::SqliteRow) -> Result<ExternalSourceTrustPolicy> {
    let policy = ExternalSourceTrustPolicy {
        policy_id: ExternalSourceTrustPolicyId(Uuid::parse_str(row.get::<&str, _>("policy_id"))?),
        source_kind: parse_source_kind(row.get::<&str, _>("source_kind"))?,
        source_id: ExternalSourceId::new(row.get::<&str, _>("source_id"))?,
        allowed_credential_scopes: parse_json_array(
            row.get::<&str, _>("allowed_credential_scopes_json"),
            parse_credential_scope,
        )?,
        allowed_tool_permission_levels: parse_json_array(
            row.get::<&str, _>("allowed_tool_permission_levels_json"),
            parse_tool_permission_level,
        )?,
        allowed_transports: parse_json_array(
            row.get::<&str, _>("allowed_transports_json"),
            parse_source_transport,
        )?,
        allow_network_egress: row.get::<i64, _>("allow_network_egress") == 1,
        allow_local_process: row.get::<i64, _>("allow_local_process") == 1,
        secret_injection_mode: parse_secret_injection_mode(
            row.get::<&str, _>("secret_injection_mode"),
        )?,
        diagnostics_visibility: parse_diagnostics_visibility(
            row.get::<&str, _>("diagnostics_visibility"),
        )?,
        approval_requirement_override: row
            .get::<Option<String>, _>("approval_requirement_override")
            .as_deref()
            .map(parse_approval_requirement)
            .transpose()?,
        redaction_policy_ref: row.get("redaction_policy_ref"),
        readiness_state: parse_readiness_state(row.get::<&str, _>("readiness_state"))?,
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    };
    policy.validate()?;
    Ok(policy)
}

fn parse_json_array<T>(value: &str, parse_item: impl Fn(&str) -> Result<T>) -> Result<Vec<T>> {
    serde_json::from_str::<Vec<String>>(value)?
        .into_iter()
        .map(|item| parse_item(&item))
        .collect()
}

fn parse_source_kind(value: &str) -> Result<ExternalSourceKind> {
    match value {
        "provider" => Ok(ExternalSourceKind::Provider),
        "mcp" => Ok(ExternalSourceKind::Mcp),
        "plugin" => Ok(ExternalSourceKind::Plugin),
        "channel" => Ok(ExternalSourceKind::Channel),
        "hook" => Ok(ExternalSourceKind::Hook),
        "knowledge" => Ok(ExternalSourceKind::Knowledge),
        _ => Err(anyhow!("unknown external source kind: {value}")),
    }
}

fn parse_credential_scope(value: &str) -> Result<CredentialScope> {
    match value {
        "provider" => Ok(CredentialScope::Provider),
        "mcp" => Ok(CredentialScope::Mcp),
        "plugin" => Ok(CredentialScope::Plugin),
        "channel" => Ok(CredentialScope::Channel),
        "workspace" => Ok(CredentialScope::Workspace),
        "knowledge" => Ok(CredentialScope::Knowledge),
        _ => Err(anyhow!("unknown credential scope: {value}")),
    }
}

fn parse_tool_permission_level(value: &str) -> Result<ToolPermissionLevel> {
    match value {
        "none" => Ok(ToolPermissionLevel::None),
        "read" => Ok(ToolPermissionLevel::Read),
        "write" => Ok(ToolPermissionLevel::Write),
        "execute" => Ok(ToolPermissionLevel::Execute),
        "dangerous" => Ok(ToolPermissionLevel::Dangerous),
        _ => Err(anyhow!("unknown tool permission level: {value}")),
    }
}

fn parse_source_transport(value: &str) -> Result<SourceTransport> {
    match value {
        "stdio" => Ok(SourceTransport::Stdio),
        "http" => Ok(SourceTransport::Http),
        "sse" => Ok(SourceTransport::Sse),
        "local" => Ok(SourceTransport::Local),
        _ => Err(anyhow!("unknown source transport: {value}")),
    }
}

fn parse_secret_injection_mode(value: &str) -> Result<SecretInjectionMode> {
    match value {
        "none" => Ok(SecretInjectionMode::None),
        "env_reference_only" => Ok(SecretInjectionMode::EnvReferenceOnly),
        "file_reference_only" => Ok(SecretInjectionMode::FileReferenceOnly),
        _ => Err(anyhow!("unknown secret injection mode: {value}")),
    }
}

fn parse_diagnostics_visibility(value: &str) -> Result<SourceDiagnosticsVisibility> {
    match value {
        "hidden" => Ok(SourceDiagnosticsVisibility::Hidden),
        "redacted_summary" => Ok(SourceDiagnosticsVisibility::RedactedSummary),
        "full_metadata" => Ok(SourceDiagnosticsVisibility::FullMetadata),
        _ => Err(anyhow!("unknown source diagnostics visibility: {value}")),
    }
}

fn parse_approval_requirement(value: &str) -> Result<TrustApprovalRequirement> {
    match value {
        "default" => Ok(TrustApprovalRequirement::Default),
        "always" => Ok(TrustApprovalRequirement::Always),
        "never_auto_approve" => Ok(TrustApprovalRequirement::NeverAutoApprove),
        _ => Err(anyhow!("unknown trust approval requirement: {value}")),
    }
}

fn parse_readiness_state(value: &str) -> Result<ExternalSourceTrustReadinessState> {
    match value {
        "trusted" => Ok(ExternalSourceTrustReadinessState::Trusted),
        "needs_review" => Ok(ExternalSourceTrustReadinessState::NeedsReview),
        "blocked" => Ok(ExternalSourceTrustReadinessState::Blocked),
        _ => Err(anyhow!(
            "unknown external source trust readiness state: {value}"
        )),
    }
}
