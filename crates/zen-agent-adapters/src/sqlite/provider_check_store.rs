use std::collections::{BTreeMap, HashSet};

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sqlx::Row;
use uuid::Uuid;
use zen_agent_domain::{ProviderCheckEvidence, ProviderCheckEvidenceInput};
use zen_agent_ports::ProviderCheckStorePort;

use super::SqliteRuntimeStateStore;

#[async_trait]
impl ProviderCheckStorePort for SqliteRuntimeStateStore {
    async fn record_provider_check_evidence(
        &self,
        evidence: ProviderCheckEvidence,
    ) -> Result<ProviderCheckEvidence> {
        if evidence.redaction_marker != "secret_redacted" {
            return Err(anyhow!("provider check evidence must be redaction safe"));
        }

        sqlx::query(
            r#"
            INSERT INTO provider_check_evidence (
                id,
                provider,
                provider_family,
                profile_name,
                profile_id,
                active_model,
                api_format,
                api_version,
                base_url_host_summary,
                transport,
                credential_ref,
                trust_state,
                endpoint_posture,
                redaction_marker,
                checked_at,
                status,
                reason_code,
                message
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)
            "#,
        )
        .bind(Uuid::new_v4().to_string())
        .bind(evidence.provider.clone())
        .bind(evidence.provider_family.clone())
        .bind(evidence.profile_name.clone())
        .bind(evidence.profile_id.clone())
        .bind(evidence.active_model.clone())
        .bind(evidence.api_format.clone())
        .bind(evidence.api_version.clone())
        .bind(evidence.base_url_host_summary.clone())
        .bind(evidence.transport.clone())
        .bind(evidence.credential_ref.clone())
        .bind(evidence.trust_state.clone())
        .bind(evidence.endpoint_posture.clone())
        .bind(evidence.redaction_marker.clone())
        .bind(evidence.checked_at.clone())
        .bind(evidence.status.clone())
        .bind(evidence.reason_code.clone())
        .bind(evidence.message.clone())
        .execute(&self.pool)
        .await?;

        Ok(evidence)
    }

    async fn latest_provider_check_evidence(
        &self,
        profile_name: &str,
    ) -> Result<Option<ProviderCheckEvidence>> {
        let row = sqlx::query(
            r#"
            SELECT provider, provider_family, profile_name, profile_id, active_model,
                   api_format, api_version, base_url_host_summary, transport,
                   credential_ref, trust_state, endpoint_posture, redaction_marker,
                   checked_at, status, reason_code, message
            FROM provider_check_evidence
            WHERE profile_name = ?1
            ORDER BY checked_at DESC, id DESC
            LIMIT 1
            "#,
        )
        .bind(profile_name)
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_provider_check_evidence_row).transpose()
    }

    async fn latest_provider_check_evidence_batch(
        &self,
        profile_names: &[String],
    ) -> Result<BTreeMap<String, ProviderCheckEvidence>> {
        if profile_names.is_empty() {
            return Ok(BTreeMap::new());
        }
        let requested: HashSet<&str> = profile_names.iter().map(String::as_str).collect();
        let rows = sqlx::query(
            r#"
            SELECT provider, provider_family, profile_name, profile_id, active_model,
                   api_format, api_version, base_url_host_summary, transport,
                   credential_ref, trust_state, endpoint_posture, redaction_marker,
                   checked_at, status, reason_code, message
            FROM (
                SELECT provider, provider_family, profile_name, profile_id, active_model,
                       api_format, api_version, base_url_host_summary, transport,
                       credential_ref, trust_state, endpoint_posture, redaction_marker,
                       checked_at, status, reason_code, message,
                       ROW_NUMBER() OVER (
                           PARTITION BY profile_name
                           ORDER BY checked_at DESC, id DESC
                       ) AS rn
                FROM provider_check_evidence
            )
            WHERE rn = 1
            "#,
        )
        .fetch_all(&self.pool)
        .await?;

        let mut results = BTreeMap::new();
        for row in rows {
            let evidence = map_provider_check_evidence_row(row)?;
            if requested.contains(evidence.profile_name.as_str()) {
                results.insert(evidence.profile_name.clone(), evidence);
            }
        }
        Ok(results)
    }
}

fn map_provider_check_evidence_row(row: sqlx::sqlite::SqliteRow) -> Result<ProviderCheckEvidence> {
    let evidence = ProviderCheckEvidence::new(ProviderCheckEvidenceInput {
        provider: row.get("provider"),
        provider_family: row.get("provider_family"),
        profile_name: row.get("profile_name"),
        profile_id: row.get("profile_id"),
        active_model: row.get("active_model"),
        api_format: row.get("api_format"),
        api_version: row.get("api_version"),
        base_url_host_summary: row.get("base_url_host_summary"),
        transport: row.get("transport"),
        credential_ref: row.get("credential_ref"),
        trust_state: row.get("trust_state"),
        endpoint_posture: row.get("endpoint_posture"),
        checked_at: row.get("checked_at"),
        status: row.get("status"),
        reason_code: row.get("reason_code"),
        message: row.get("message"),
    })?;
    if evidence.redaction_marker != row.get::<String, _>("redaction_marker") {
        return Err(anyhow!("provider check evidence redaction marker mismatch"));
    }
    Ok(evidence)
}
