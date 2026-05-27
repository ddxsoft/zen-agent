use anyhow::Result;
use zen_agent_domain::{
    CredentialReference, ProviderApiFormat, ProviderAuthSource, ProviderModelDescriptor,
    ProviderCheckEvidence, ProviderCheckEvidenceInput, ProviderProfile, ProviderProfileId,
    ProviderProfileName, ProviderProfileReadinessState,
};

#[test]
fn provider_profile_vocabulary_string_values_are_stable() {
    assert_eq!(ProviderApiFormat::Stub.as_str(), "stub");
    assert_eq!(
        ProviderApiFormat::OpenAiCompatible.as_str(),
        "openai_compatible"
    );
    assert_eq!(ProviderAuthSource::None.as_str(), "none");
    assert_eq!(ProviderAuthSource::CredentialRef.as_str(), "credential_ref");
    assert_eq!(ProviderProfileReadinessState::Ready.as_str(), "ready");
    assert_eq!(ProviderProfileReadinessState::Blocked.as_str(), "blocked");
}

#[test]
fn anthropic_provider_vocabulary_string_values_are_stable() {
    use zen_agent_domain::{
        ProviderEndpointPosture, ProviderFamily, ProviderProfileReasonCode,
    };

    assert_eq!(
        ProviderApiFormat::AnthropicCompatible.as_str(),
        "anthropic_compatible"
    );
    assert_eq!(ProviderFamily::Anthropic.as_str(), "anthropic");
    assert_eq!(
        ProviderFamily::parse("anthropic").unwrap(),
        ProviderFamily::Anthropic
    );
    assert!(ProviderFamily::parse("gemini").is_err());

    assert_eq!(
        ProviderEndpointPosture::DefaultHost.as_str(),
        "default_host"
    );
    assert_eq!(
        ProviderEndpointPosture::CustomHost.as_str(),
        "custom_host"
    );
    assert_eq!(
        ProviderEndpointPosture::BlockedInsecureHttp.as_str(),
        "blocked_insecure_http"
    );
    assert_eq!(
        ProviderEndpointPosture::NetworkEgressDenied.as_str(),
        "network_egress_denied"
    );

    assert_eq!(
        ProviderProfileReasonCode::AnthropicProfileReady.as_str(),
        "provider.anthropic.profile.ready"
    );
    assert_eq!(
        ProviderProfileReasonCode::AnthropicCredentialMissing.as_str(),
        "provider.anthropic.credential.missing"
    );
    assert_eq!(
        ProviderProfileReasonCode::AnthropicTrustBlocked.as_str(),
        "provider.anthropic.trust.blocked"
    );
    assert_eq!(
        ProviderProfileReasonCode::AnthropicEndpointInvalid.as_str(),
        "provider.anthropic.endpoint.invalid"
    );
    assert_eq!(
        ProviderProfileReasonCode::AnthropicApiVersionMissing.as_str(),
        "provider.anthropic.api_version.missing"
    );
}

#[test]
fn provider_check_evidence_is_redaction_safe_and_serializable() -> anyhow::Result<()> {
    let evidence = ProviderCheckEvidence::new(ProviderCheckEvidenceInput {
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
        checked_at: "2026-05-28T00:00:00Z".to_owned(),
        status: "ready".to_owned(),
        reason_code: "provider.anthropic.check.ready".to_owned(),
        message: "Provider check succeeded".to_owned(),
    })?;

    assert_eq!(evidence.provider_family, "anthropic");
    assert_eq!(evidence.api_format, "anthropic_compatible");
    assert_eq!(evidence.redaction_marker, "secret_redacted");
    assert!(serde_json::to_string(&evidence)?.contains("credential_ref"));
    assert!(!serde_json::to_string(&evidence)?.contains("sk-ant"));
    Ok(())
}

#[test]
fn provider_profile_name_rejects_empty_or_unsafe_values() -> Result<()> {
    let name = ProviderProfileName::new("default-openai")?;
    assert_eq!(name.as_str(), "default-openai");
    assert!(ProviderProfileName::new("").is_err());
    assert!(ProviderProfileName::new("../default").is_err());
    assert!(ProviderProfileName::new("default openai").is_err());
    assert!(ProviderProfileName::new("default/openai").is_err());
    Ok(())
}

#[test]
fn provider_profile_validates_models_context_and_credential_ref() -> Result<()> {
    let profile = ProviderProfile::new(
        ProviderProfileId::new_for_test("00000000-0000-0000-0000-000000000031")?,
        ProviderProfileName::new("default-openai")?,
        "openai-compatible".to_owned(),
        ProviderApiFormat::OpenAiCompatible,
        ProviderAuthSource::CredentialRef,
        Some(CredentialReference::new("provider.openai.default")?),
        Some("https://api.example.test/v1".to_owned()),
        None,
        "qwen2.5-coder".to_owned(),
        "qwen2.5-coder".to_owned(),
        vec![ProviderModelDescriptor::new(
            "qwen2.5-coder",
            "Qwen Coder",
            Some(8_000),
            true,
            true,
        )],
        "supported".to_owned(),
        None,
        "supported".to_owned(),
        None,
        8_000,
        6_000,
        ProviderProfileReadinessState::Ready,
        Some("provider.default".to_owned()),
    )?;

    assert_eq!(profile.default_model, "qwen2.5-coder");
    assert_eq!(profile.active_model, "qwen2.5-coder");
    assert_eq!(
        profile.base_url_host_summary.as_deref(),
        Some("api.example.test")
    );
    let serialized = serde_json::to_string(&profile)?;
    assert!(serialized.contains("provider.openai.default"));
    assert!(!serialized.contains("sk-live-secret"));
    Ok(())
}

#[test]
fn anthropic_provider_profile_requires_credential_and_api_version() -> Result<()> {
    let profile = ProviderProfile::new(
        ProviderProfileId::new_for_test("00000000-0000-0000-0000-000000000751")?,
        ProviderProfileName::new("anthropic-default")?,
        "anthropic".to_owned(),
        ProviderApiFormat::AnthropicCompatible,
        ProviderAuthSource::CredentialRef,
        Some(CredentialReference::new("provider.anthropic.default")?),
        Some("https://api.anthropic.com".to_owned()),
        Some("2023-06-01".to_owned()),
        "claude-sonnet".to_owned(),
        "claude-sonnet".to_owned(),
        vec![ProviderModelDescriptor::new(
            "claude-sonnet",
            "Claude Sonnet",
            Some(200_000),
            true,
            false,
        )],
        "supported".to_owned(),
        None,
        "unsupported".to_owned(),
        Some("not_enabled_in_m1".to_owned()),
        200_000,
        160_000,
        ProviderProfileReadinessState::Ready,
        Some("provider.anthropic.default".to_owned()),
    )?;

    assert_eq!(profile.provider_family().as_str(), "anthropic");
    assert_eq!(profile.api_version.as_deref(), Some("2023-06-01"));
    assert_eq!(profile.endpoint_posture(true).as_str(), "default_host");
    assert_eq!(
        profile.base_url_host_summary.as_deref(),
        Some("api.anthropic.com")
    );
    let serialized = serde_json::to_string(&profile)?;
    assert!(serialized.contains("provider.anthropic.default"));
    assert!(!serialized.contains("sk-ant-live-secret"));
    Ok(())
}

#[test]
fn anthropic_provider_profile_rejects_missing_api_version_or_credential() -> Result<()> {
    let model = ProviderModelDescriptor::new(
        "claude-sonnet",
        "Claude Sonnet",
        Some(200_000),
        true,
        false,
    );

    let missing_api_version = ProviderProfile::new(
        ProviderProfileId::new_for_test("00000000-0000-0000-0000-000000000752")?,
        ProviderProfileName::new("anthropic-missing-version")?,
        "anthropic".to_owned(),
        ProviderApiFormat::AnthropicCompatible,
        ProviderAuthSource::CredentialRef,
        Some(CredentialReference::new("provider.anthropic.default")?),
        Some("https://api.anthropic.com".to_owned()),
        None,
        "claude-sonnet".to_owned(),
        "claude-sonnet".to_owned(),
        vec![model.clone()],
        "supported".to_owned(),
        None,
        "unsupported".to_owned(),
        None,
        200_000,
        160_000,
        ProviderProfileReadinessState::Blocked,
        Some("provider.anthropic.default".to_owned()),
    );
    assert!(missing_api_version
        .unwrap_err()
        .to_string()
        .contains("api_version"));

    let missing_credential = ProviderProfile::new(
        ProviderProfileId::new_for_test("00000000-0000-0000-0000-000000000753")?,
        ProviderProfileName::new("anthropic-missing-credential")?,
        "anthropic".to_owned(),
        ProviderApiFormat::AnthropicCompatible,
        ProviderAuthSource::CredentialRef,
        None,
        Some("https://api.anthropic.com".to_owned()),
        Some("2023-06-01".to_owned()),
        "claude-sonnet".to_owned(),
        "claude-sonnet".to_owned(),
        vec![model],
        "supported".to_owned(),
        None,
        "unsupported".to_owned(),
        None,
        200_000,
        160_000,
        ProviderProfileReadinessState::Blocked,
        Some("provider.anthropic.default".to_owned()),
    );
    assert!(missing_credential
        .unwrap_err()
        .to_string()
        .contains("credential_ref"));
    Ok(())
}

#[test]
fn anthropic_provider_profile_blocks_insecure_public_http_endpoint() -> Result<()> {
    let profile = ProviderProfile::new(
        ProviderProfileId::new_for_test("00000000-0000-0000-0000-000000000754")?,
        ProviderProfileName::new("anthropic-insecure")?,
        "anthropic".to_owned(),
        ProviderApiFormat::AnthropicCompatible,
        ProviderAuthSource::CredentialRef,
        Some(CredentialReference::new("provider.anthropic.default")?),
        Some("http://api.anthropic.com".to_owned()),
        Some("2023-06-01".to_owned()),
        "claude-sonnet".to_owned(),
        "claude-sonnet".to_owned(),
        vec![ProviderModelDescriptor::new(
            "claude-sonnet",
            "Claude Sonnet",
            Some(200_000),
            true,
            false,
        )],
        "supported".to_owned(),
        None,
        "unsupported".to_owned(),
        None,
        200_000,
        160_000,
        ProviderProfileReadinessState::Blocked,
        Some("provider.anthropic.default".to_owned()),
    );

    assert!(profile.unwrap_err().to_string().contains("insecure http"));
    Ok(())
}

#[test]
fn provider_profile_rejects_disallowed_active_model_and_invalid_context() -> Result<()> {
    let model = ProviderModelDescriptor::new("allowed", "Allowed", Some(8_000), true, true);
    let base = ProviderProfile::new(
        ProviderProfileId::new_for_test("00000000-0000-0000-0000-000000000032")?,
        ProviderProfileName::new("bad-profile")?,
        "stub".to_owned(),
        ProviderApiFormat::Stub,
        ProviderAuthSource::None,
        None,
        None,
        None,
        "allowed".to_owned(),
        "missing".to_owned(),
        vec![model.clone()],
        "supported".to_owned(),
        None,
        "supported".to_owned(),
        None,
        8_000,
        6_000,
        ProviderProfileReadinessState::Ready,
        None,
    );
    assert!(base.is_err());

    let invalid_threshold = ProviderProfile::new(
        ProviderProfileId::new_for_test("00000000-0000-0000-0000-000000000033")?,
        ProviderProfileName::new("bad-context")?,
        "stub".to_owned(),
        ProviderApiFormat::Stub,
        ProviderAuthSource::None,
        None,
        None,
        None,
        "allowed".to_owned(),
        "allowed".to_owned(),
        vec![model],
        "supported".to_owned(),
        None,
        "supported".to_owned(),
        None,
        8_000,
        8_000,
        ProviderProfileReadinessState::Ready,
        None,
    );
    assert!(invalid_threshold.is_err());
    Ok(())
}
