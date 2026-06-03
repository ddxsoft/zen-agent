use zen_agent_domain::ProviderApiFormat;
use zen_agent_llm_bridge::catalog::{
    capability_requirement_from_provider_status, catalog_provider_kind_for_api_format,
    catalog_route_candidates_from_runtime_projection,
};
use zen_agent_llm_bridge::config::{
    provider_status_to_runtime_config, ZenAgentProviderStatusInput,
};

fn ready_status() -> ZenAgentProviderStatusInput {
    ZenAgentProviderStatusInput {
        profile_id: "default".to_owned(),
        provider_id: "anthropic".to_owned(),
        api_format: ProviderApiFormat::AnthropicCompatible,
        base_url: Some("https://api.anthropic.com".to_owned()),
        api_version: Some("2023-06-01".to_owned()),
        credential_ref: None,
        credential_env_names: vec!["ANTHROPIC_API_KEY".to_owned()],
        active_model: "claude-3-5-sonnet-latest".to_owned(),
        supports_tools: true,
        supports_streaming: true,
        max_context_units: Some(200_000),
        readiness_state: "ready".to_owned(),
        trust_state: "trusted".to_owned(),
    }
}

#[test]
fn maps_provider_status_to_catalog_capability_requirement() {
    let requirement = capability_requirement_from_provider_status(&ready_status());

    assert!(requirement.needs_tools);
    assert!(requirement.needs_streaming);
    assert_eq!(requirement.estimated_context_tokens, Some(200_000));
}

#[test]
fn maps_zen_provider_api_format_to_catalog_provider_kind() {
    let kind = catalog_provider_kind_for_api_format(ProviderApiFormat::AnthropicCompatible);

    assert_eq!(format!("{kind:?}"), "Anthropic");
}

#[test]
fn builds_catalog_route_candidates_from_runtime_projection() {
    let projection = provider_status_to_runtime_config(&ready_status()).unwrap();
    let candidates = catalog_route_candidates_from_runtime_projection(&projection).unwrap();

    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].provider_id, "anthropic");
    assert_eq!(candidates[0].model, "claude-3-5-sonnet-latest");
}
