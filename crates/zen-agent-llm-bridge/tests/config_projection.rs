use taiyi_llm_config::{LlmProviderCredentialConfig, LlmProviderKind};
use zen_agent_domain::ProviderApiFormat;
use zen_agent_llm_bridge::config::{
    provider_status_to_runtime_config, ZenAgentProviderStatusInput,
};

#[test]
fn projects_ready_openai_provider_status_to_runtime_config() {
    let projection = provider_status_to_runtime_config(&status(
        "profile-openai",
        "openai",
        ProviderApiFormat::OpenAiCompatible,
    ))
    .expect("ready provider should project");

    assert_eq!(projection.active_profile_id, "profile-openai");
    assert_eq!(projection.config.providers.len(), 1);
    assert_eq!(
        projection.config.providers[0].kind,
        LlmProviderKind::OpenAiCompatible
    );
    assert_eq!(
        projection.config.providers[0].credential,
        LlmProviderCredentialConfig::Env {
            names: vec!["OPENAI_API_KEY".to_owned()]
        }
    );
    assert!(projection.config.providers[0].capabilities.tool_calling);
    assert!(projection.config.providers[0].capabilities.streaming);
    assert_eq!(projection.config.providers[0].defaults.timeout_ms, None);
    assert_eq!(projection.config.providers[0].defaults.max_retries, None);
    assert_eq!(
        projection.config.providers[0].defaults.response_format_json_object,
        None
    );
    assert_eq!(
        projection.config.profiles[0].routes[0].model.as_deref(),
        Some("gpt-test")
    );
}

#[test]
fn projects_anthropic_and_stub_provider_kinds() {
    let anthropic = provider_status_to_runtime_config(&status(
        "profile-anthropic",
        "anthropic",
        ProviderApiFormat::AnthropicCompatible,
    ))
    .expect("anthropic provider should project");
    assert_eq!(
        anthropic.config.providers[0].kind,
        LlmProviderKind::Anthropic
    );

    let stub =
        provider_status_to_runtime_config(&status("profile-stub", "stub", ProviderApiFormat::Stub))
            .expect("stub provider should project");
    assert_eq!(stub.config.providers[0].kind, LlmProviderKind::Static);
    assert_eq!(stub.config.providers[0].defaults.max_retries, None);
}

#[test]
fn blocked_readiness_or_trust_prevents_runtime_config() {
    let mut blocked = status(
        "profile-openai",
        "openai",
        ProviderApiFormat::OpenAiCompatible,
    );
    blocked.readiness_state = "blocked".to_owned();

    let error = provider_status_to_runtime_config(&blocked).expect_err("blocked readiness rejects");
    assert!(error.to_string().contains("not ready"));

    let mut trust_blocked = status(
        "profile-openai",
        "openai",
        ProviderApiFormat::OpenAiCompatible,
    );
    trust_blocked.trust_state = "blocked".to_owned();

    let error =
        provider_status_to_runtime_config(&trust_blocked).expect_err("blocked trust rejects");
    assert!(error.to_string().contains("trust"));
}

fn status(
    profile_id: &str,
    provider: &str,
    api_format: ProviderApiFormat,
) -> ZenAgentProviderStatusInput {
    ZenAgentProviderStatusInput {
        profile_id: profile_id.to_owned(),
        provider_id: provider.to_owned(),
        api_format,
        base_url: Some("https://api.example.test/v1".to_owned()),
        api_version: Some("2023-06-01".to_owned()),
        credential_ref: Some("main-provider-key".to_owned()),
        credential_env_names: vec!["OPENAI_API_KEY".to_owned()],
        active_model: "gpt-test".to_owned(),
        supports_tools: true,
        supports_streaming: true,
        max_context_units: Some(128_000),
        readiness_state: "ready".to_owned(),
        trust_state: "trusted".to_owned(),
    }
}
