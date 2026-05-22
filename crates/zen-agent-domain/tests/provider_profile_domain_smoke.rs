use anyhow::Result;
use zen_agent_domain::{
    CredentialReference, ProviderApiFormat, ProviderAuthSource, ProviderModelDescriptor,
    ProviderProfile, ProviderProfileId, ProviderProfileName, ProviderProfileReadinessState,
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
