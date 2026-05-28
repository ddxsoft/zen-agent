use std::sync::{Arc, Mutex};

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use zen_agent_app::{
    build_provider_profile_readiness_check_for_test, run_provider_check, ProviderCheckRequest,
    ProviderCheckRunInput, ProviderCheckRunOutput, ProviderCheckRunner,
    ProviderProfileReadinessInput,
};
use zen_agent_domain::{
    CredentialReference, ProviderApiFormat, ProviderAuthSource, ProviderCheckEvidence,
    ProviderModelDescriptor, ProviderProfile, ProviderProfileId, ProviderProfileName,
    ProviderProfileReadinessState,
};
use zen_agent_ports::{
    ProviderCheckStorePort, ProviderProfileStorePort, SwitchActiveModelRequest,
    SwitchActiveProfileRequest,
};

#[tokio::test]
async fn provider_check_records_redacted_success_evidence() -> Result<()> {
    let store = Arc::new(InMemoryProviderStore::with_active_profile(
        anthropic_profile()?,
    ));
    let runner = Arc::new(FakeProviderCheckRunner::success());

    let snapshot = run_provider_check(
        store.clone(),
        store.clone(),
        runner.clone(),
        ProviderCheckRequest { profile_name: None },
    )
    .await?;

    assert_eq!(runner.calls(), 1);
    assert_eq!(snapshot.provider, "anthropic");
    assert_eq!(snapshot.provider_family, "anthropic");
    assert_eq!(snapshot.profile_name, "anthropic-runtime");
    assert_eq!(snapshot.active_model, "claude-sonnet-4-5");
    assert_eq!(snapshot.api_format, "anthropic_compatible");
    assert_eq!(snapshot.api_version.as_deref(), Some("2023-06-01"));
    assert_eq!(
        snapshot.credential_ref.as_deref(),
        Some("ZEN_AGENT_TEST_ANTHROPIC_API_KEY")
    );
    assert_eq!(snapshot.status, "ready");
    assert_eq!(snapshot.reason_code, "provider.anthropic.check.ready");
    assert_eq!(snapshot.redaction_marker, "secret_redacted");

    let latest = store
        .latest_provider_check_evidence("anthropic-runtime")
        .await?
        .expect("latest evidence");
    let serialized = serde_json::to_string(&latest)?;
    assert!(serialized.contains("credential_ref"));
    assert!(!serialized.contains("sk-ant"));
    Ok(())
}

#[tokio::test]
async fn provider_check_records_auth_rejected_without_secret() -> Result<()> {
    let store = Arc::new(InMemoryProviderStore::with_active_profile(
        anthropic_profile()?,
    ));
    let runner = Arc::new(FakeProviderCheckRunner::auth_rejected());

    let snapshot = run_provider_check(
        store,
        Arc::new(InMemoryProviderStore::default()),
        runner,
        ProviderCheckRequest { profile_name: None },
    )
    .await?;

    assert_eq!(snapshot.status, "failed");
    assert_eq!(
        snapshot.reason_code,
        "provider.anthropic.check.auth_rejected"
    );
    assert_eq!(snapshot.redaction_marker, "secret_redacted");
    assert!(!serde_json::to_string(&snapshot)?.contains("sk-ant"));
    Ok(())
}

#[test]
fn provider_readiness_does_not_run_provider_check() {
    let runner = FakeProviderCheckRunner::success();
    let check = build_provider_profile_readiness_check_for_test(ProviderProfileReadinessInput {
        active_profile_name: Some("anthropic-runtime".to_owned()),
        provider: Some("anthropic".to_owned()),
        provider_family: Some("anthropic".to_owned()),
        api_format: Some("anthropic_compatible".to_owned()),
        api_version: Some("2023-06-01".to_owned()),
        endpoint_posture: Some("default_host".to_owned()),
        base_url_host_summary: Some("api.anthropic.com".to_owned()),
        credential_ref: Some("ZEN_AGENT_TEST_ANTHROPIC_API_KEY".to_owned()),
        credential_state: Some("configured".to_owned()),
        default_model: Some("claude-sonnet-4-5".to_owned()),
        active_model: Some("claude-sonnet-4-5".to_owned()),
        allowed_model_count: 1,
        tool_calls_state: "supported".to_owned(),
        streaming_state: "unsupported".to_owned(),
        max_context_units: Some(200_000),
        auto_compact_threshold: Some(160_000),
        readiness_state: "ready".to_owned(),
        trust_policy_ref: Some("provider.anthropic.default".to_owned()),
        trust_policy_state: Some("trusted".to_owned()),
        reason_codes: vec!["provider.anthropic.profile.ready".to_owned()],
    });

    assert_eq!(check.reason_code, "readiness.provider_profile.ready");
    assert_eq!(runner.calls(), 0);
}

#[derive(Default)]
struct InMemoryProviderStore {
    profiles: Mutex<Vec<ProviderProfile>>,
    active: Mutex<Option<String>>,
    evidence: Mutex<Vec<ProviderCheckEvidence>>,
}

impl InMemoryProviderStore {
    fn with_active_profile(profile: ProviderProfile) -> Self {
        Self {
            active: Mutex::new(Some(profile.profile_name.as_str().to_owned())),
            profiles: Mutex::new(vec![profile]),
            evidence: Mutex::new(Vec::new()),
        }
    }
}

#[async_trait]
impl ProviderProfileStorePort for InMemoryProviderStore {
    async fn upsert_provider_profile(&self, profile: ProviderProfile) -> Result<ProviderProfile> {
        self.profiles.lock().unwrap().push(profile.clone());
        Ok(profile)
    }

    async fn list_provider_profiles(&self) -> Result<Vec<ProviderProfile>> {
        Ok(self.profiles.lock().unwrap().clone())
    }

    async fn get_provider_profile_by_name(
        &self,
        name: &ProviderProfileName,
    ) -> Result<Option<ProviderProfile>> {
        Ok(self
            .profiles
            .lock()
            .unwrap()
            .iter()
            .find(|profile| profile.profile_name.as_str() == name.as_str())
            .cloned())
    }

    async fn get_active_provider_profile(&self) -> Result<Option<ProviderProfile>> {
        let Some(active) = self.active.lock().unwrap().clone() else {
            return Ok(None);
        };
        Ok(self
            .profiles
            .lock()
            .unwrap()
            .iter()
            .find(|profile| profile.profile_name.as_str() == active)
            .cloned())
    }

    async fn switch_active_provider_profile(
        &self,
        request: SwitchActiveProfileRequest,
    ) -> Result<Option<ProviderProfile>> {
        *self.active.lock().unwrap() = Some(request.profile_name.as_str().to_owned());
        self.get_active_provider_profile().await
    }

    async fn switch_active_model(
        &self,
        _request: SwitchActiveModelRequest,
    ) -> Result<Option<ProviderProfile>> {
        Err(anyhow!("not used"))
    }
}

#[async_trait]
impl ProviderCheckStorePort for InMemoryProviderStore {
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
            .find(|evidence| evidence.profile_name == profile_name)
            .cloned())
    }
}

struct FakeProviderCheckRunner {
    output: ProviderCheckRunOutput,
    calls: Mutex<usize>,
}

impl FakeProviderCheckRunner {
    fn success() -> Self {
        Self {
            output: ProviderCheckRunOutput {
                status: "ready".to_owned(),
                reason_code: "provider.anthropic.check.ready".to_owned(),
                message: "Provider check succeeded".to_owned(),
            },
            calls: Mutex::new(0),
        }
    }

    fn auth_rejected() -> Self {
        Self {
            output: ProviderCheckRunOutput {
                status: "failed".to_owned(),
                reason_code: "provider.anthropic.check.auth_rejected".to_owned(),
                message: "Provider rejected authentication".to_owned(),
            },
            calls: Mutex::new(0),
        }
    }

    fn calls(&self) -> usize {
        *self.calls.lock().unwrap()
    }
}

#[async_trait]
impl ProviderCheckRunner for FakeProviderCheckRunner {
    async fn check(&self, input: ProviderCheckRunInput) -> Result<ProviderCheckRunOutput> {
        *self.calls.lock().unwrap() += 1;
        assert_eq!(input.provider, "anthropic");
        assert_eq!(input.api_format, "anthropic_compatible");
        assert_eq!(input.api_version.as_deref(), Some("2023-06-01"));
        assert_eq!(
            input.credential_ref.as_deref(),
            Some("ZEN_AGENT_TEST_ANTHROPIC_API_KEY")
        );
        Ok(self.output.clone())
    }
}

fn anthropic_profile() -> Result<ProviderProfile> {
    ProviderProfile::new(
        ProviderProfileId::new_for_test("00000000-0000-0000-0000-000000000761")?,
        ProviderProfileName::new("anthropic-runtime")?,
        "anthropic".to_owned(),
        ProviderApiFormat::AnthropicCompatible,
        ProviderAuthSource::CredentialRef,
        Some(CredentialReference::new(
            "ZEN_AGENT_TEST_ANTHROPIC_API_KEY",
        )?),
        Some("https://api.anthropic.com".to_owned()),
        Some("2023-06-01".to_owned()),
        "claude-sonnet-4-5".to_owned(),
        "claude-sonnet-4-5".to_owned(),
        vec![ProviderModelDescriptor::new(
            "claude-sonnet-4-5",
            "Claude Sonnet 4.5",
            Some(200_000),
            true,
            false,
        )],
        "supported".to_owned(),
        None,
        "unsupported".to_owned(),
        Some("not_enabled_in_m3".to_owned()),
        200_000,
        160_000,
        ProviderProfileReadinessState::Ready,
        Some("provider.anthropic.default".to_owned()),
    )
}
