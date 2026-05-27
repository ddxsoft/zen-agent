use std::sync::Mutex;

use anyhow::Result;
use zen_agent_domain::{ProviderCheckEvidence, ProviderCheckEvidenceInput};
use zen_agent_ports::ProviderCheckStorePort;

#[derive(Default)]
struct InMemoryProviderCheckStore {
    evidence: Mutex<Vec<ProviderCheckEvidence>>,
}

#[async_trait::async_trait]
impl ProviderCheckStorePort for InMemoryProviderCheckStore {
    async fn record_provider_check_evidence(
        &self,
        evidence: ProviderCheckEvidence,
    ) -> Result<ProviderCheckEvidence> {
        self.evidence.lock().unwrap().push(evidence.clone());
        Ok(evidence)
    }

    async fn latest_provider_check_evidence(
        &self,
        profile_name: &str,
    ) -> Result<Option<ProviderCheckEvidence>> {
        Ok(self
            .evidence
            .lock()
            .unwrap()
            .iter()
            .rev()
            .filter(|evidence| evidence.profile_name == profile_name)
            .next()
            .cloned())
    }
}

#[tokio::test]
async fn provider_check_store_records_and_returns_latest_by_profile() -> anyhow::Result<()> {
    let store = InMemoryProviderCheckStore::default();
    store
        .record_provider_check_evidence(evidence("old", "failed"))
        .await?;
    store
        .record_provider_check_evidence(evidence("new", "ready"))
        .await?;

    let latest = store
        .latest_provider_check_evidence("anthropic-runtime")
        .await?
        .expect("latest evidence");

    assert_eq!(latest.reason_code, "provider.anthropic.check.ready");
    assert_eq!(latest.status, "ready");
    assert_eq!(latest.checked_at, "new");
    Ok(())
}

fn evidence(checked_at: &str, status: &str) -> ProviderCheckEvidence {
    ProviderCheckEvidence::new(ProviderCheckEvidenceInput {
        provider: "anthropic".to_owned(),
        provider_family: "anthropic".to_owned(),
        profile_name: "anthropic-runtime".to_owned(),
        profile_id: "profile-1".to_owned(),
        active_model: "claude-sonnet-4-5".to_owned(),
        api_format: "anthropic_compatible".to_owned(),
        api_version: Some("2023-06-01".to_owned()),
        base_url_host_summary: Some("api.anthropic.com".to_owned()),
        transport: "http".to_owned(),
        credential_ref: Some("ZEN_AGENT_TEST_ANTHROPIC_API_KEY".to_owned()),
        trust_state: "trusted".to_owned(),
        endpoint_posture: "default_host".to_owned(),
        checked_at: checked_at.to_owned(),
        status: status.to_owned(),
        reason_code: format!("provider.anthropic.check.{status}"),
        message: format!("Provider check {status}"),
    })
    .expect("valid provider check evidence")
}
