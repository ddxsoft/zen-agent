use std::sync::Arc;

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_domain::{
    ProviderCheckEvidence, ProviderCheckEvidenceInput, ProviderProfile, ProviderProfileName,
};
use zen_agent_ports::{ProviderCheckStorePort, ProviderProfileStorePort};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProviderCheckRequest {
    pub profile_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ProviderCheckSnapshot {
    pub provider: String,
    pub provider_family: String,
    pub profile_name: String,
    pub profile_id: String,
    pub active_model: String,
    pub api_format: String,
    pub api_version: Option<String>,
    pub base_url_host_summary: Option<String>,
    pub transport: String,
    pub credential_ref: Option<String>,
    pub trust_state: String,
    pub endpoint_posture: String,
    pub redaction_marker: String,
    pub checked_at: String,
    pub status: String,
    pub reason_code: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderCheckRunInput {
    pub provider: String,
    pub provider_family: String,
    pub profile_name: String,
    pub profile_id: String,
    pub active_model: String,
    pub api_format: String,
    pub api_version: Option<String>,
    pub base_url: Option<String>,
    pub base_url_host_summary: Option<String>,
    pub credential_ref: Option<String>,
    pub trust_state: String,
    pub endpoint_posture: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderCheckRunOutput {
    pub status: String,
    pub reason_code: String,
    pub message: String,
}

#[async_trait]
pub trait ProviderCheckRunner: Send + Sync {
    async fn check(&self, input: ProviderCheckRunInput) -> Result<ProviderCheckRunOutput>;
}

pub async fn run_provider_check(
    profile_store: Arc<dyn ProviderProfileStorePort>,
    check_store: Arc<dyn ProviderCheckStorePort>,
    runner: Arc<dyn ProviderCheckRunner>,
    request: ProviderCheckRequest,
) -> Result<ProviderCheckSnapshot> {
    let profile = resolve_provider_profile(profile_store.as_ref(), request.profile_name).await?;
    let credential_ref = profile
        .credential_ref
        .as_ref()
        .map(|credential_ref| credential_ref.as_str().to_owned());
    if credential_ref.is_none() {
        return Err(anyhow!("provider check requires credential_ref"));
    }

    let run_input = ProviderCheckRunInput {
        provider: profile.provider.clone(),
        provider_family: profile.provider_family().as_str().to_owned(),
        profile_name: profile.profile_name.as_str().to_owned(),
        profile_id: profile.profile_id.0.to_string(),
        active_model: profile.active_model.clone(),
        api_format: profile.api_format.as_str().to_owned(),
        api_version: profile.api_version.clone(),
        base_url: profile.base_url.clone(),
        base_url_host_summary: profile.base_url_host_summary.clone(),
        credential_ref,
        trust_state: trust_state_for_profile(&profile),
        endpoint_posture: profile.endpoint_posture(true).as_str().to_owned(),
    };
    if run_input.trust_state != "trusted" {
        return record_snapshot(
            check_store,
            &run_input,
            ProviderCheckRunOutput {
                status: "blocked".to_owned(),
                reason_code: "provider.anthropic.check.trust_blocked".to_owned(),
                message: "Provider check blocked by trust policy".to_owned(),
            },
        )
        .await;
    }

    let output = runner.check(run_input.clone()).await?;
    record_snapshot(check_store, &run_input, output).await
}

async fn resolve_provider_profile(
    profile_store: &dyn ProviderProfileStorePort,
    profile_name: Option<String>,
) -> Result<ProviderProfile> {
    if let Some(profile_name) = profile_name {
        let name = ProviderProfileName::new(profile_name)?;
        return profile_store
            .get_provider_profile_by_name(&name)
            .await?
            .ok_or_else(|| anyhow!("provider profile not found"));
    }
    profile_store
        .get_active_provider_profile()
        .await?
        .ok_or_else(|| anyhow!("active provider profile not found"))
}

async fn record_snapshot(
    check_store: Arc<dyn ProviderCheckStorePort>,
    input: &ProviderCheckRunInput,
    output: ProviderCheckRunOutput,
) -> Result<ProviderCheckSnapshot> {
    let checked_at = OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)?;
    let evidence = ProviderCheckEvidence::new(ProviderCheckEvidenceInput {
        provider: input.provider.clone(),
        provider_family: input.provider_family.clone(),
        profile_name: input.profile_name.clone(),
        profile_id: input.profile_id.clone(),
        active_model: input.active_model.clone(),
        api_format: input.api_format.clone(),
        api_version: input.api_version.clone(),
        base_url_host_summary: input.base_url_host_summary.clone(),
        transport: "http".to_owned(),
        credential_ref: input.credential_ref.clone(),
        trust_state: input.trust_state.clone(),
        endpoint_posture: input.endpoint_posture.clone(),
        checked_at,
        status: output.status,
        reason_code: output.reason_code,
        message: output.message,
    })?;
    let evidence = check_store.record_provider_check_evidence(evidence).await?;
    Ok(snapshot_from_evidence(evidence))
}

pub fn snapshot_from_evidence(evidence: ProviderCheckEvidence) -> ProviderCheckSnapshot {
    ProviderCheckSnapshot {
        provider: evidence.provider,
        provider_family: evidence.provider_family,
        profile_name: evidence.profile_name,
        profile_id: evidence.profile_id,
        active_model: evidence.active_model,
        api_format: evidence.api_format,
        api_version: evidence.api_version,
        base_url_host_summary: evidence.base_url_host_summary,
        transport: evidence.transport,
        credential_ref: evidence.credential_ref,
        trust_state: evidence.trust_state,
        endpoint_posture: evidence.endpoint_posture,
        redaction_marker: evidence.redaction_marker,
        checked_at: evidence.checked_at,
        status: evidence.status,
        reason_code: evidence.reason_code,
        message: evidence.message,
    }
}

fn trust_state_for_profile(profile: &ProviderProfile) -> String {
    if profile.trust_policy_ref.is_some() {
        "trusted".to_owned()
    } else {
        "unknown".to_owned()
    }
}
