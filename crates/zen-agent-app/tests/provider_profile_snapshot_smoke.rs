use zen_agent_app::build_provider_profile_snapshot;
use zen_agent_domain::{
    CredentialReference, ProviderApiFormat, ProviderAuthSource, ProviderModelDescriptor,
    ProviderProfile, ProviderProfileId, ProviderProfileName, ProviderProfileReadinessState,
};

#[test]
fn provider_profile_snapshot_exposes_runtime_foundation_posture() -> anyhow::Result<()> {
    let profile = ProviderProfile::new(
        ProviderProfileId::new_for_test("00000000-0000-0000-0000-000000000755")?,
        ProviderProfileName::new("anthropic-default")?,
        "anthropic".to_owned(),
        ProviderApiFormat::AnthropicCompatible,
        ProviderAuthSource::CredentialRef,
        Some(CredentialReference::new("provider.anthropic.default")?),
        Some("https://api.anthropic.com".to_owned()),
        Some("2023-06-01".to_owned()),
        "claude-test".to_owned(),
        "claude-test".to_owned(),
        vec![ProviderModelDescriptor::new(
            "claude-test",
            "Claude Test",
            Some(200_000),
            true,
            true,
        )],
        "supported".to_owned(),
        None,
        "supported".to_owned(),
        None,
        200_000,
        160_000,
        ProviderProfileReadinessState::Ready,
        Some("provider.anthropic.default".to_owned()),
    )?;

    let snapshot = build_provider_profile_snapshot(&profile);

    assert_eq!(snapshot.runtime_implementation, "taiyi");
    assert_eq!(snapshot.active_route_summary, "anthropic/claude-test");
    assert_eq!(snapshot.fallback_route_count, 0);
    assert_eq!(snapshot.catalog_validation_state, "not_enforced");

    Ok(())
}
