use taiyi_llm_catalog::{
    ModelCapabilities, ModelCatalog, ModelCatalogEntry, ModelModality, ProviderCatalogEntry,
    ProviderKind,
};
use taiyi_llm_config::{LlmProviderCredentialConfig, LlmProviderKind};
use zen_agent_domain::ProviderApiFormat;
use zen_agent_llm_bridge::config::{
    provider_status_to_runtime_config, ZenAgentFallbackRouteInput, ZenAgentProviderStatusInput,
};
use zen_agent_llm_bridge::model::{TaiyiChatModel, TaiyiChatModelMetadata};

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
        projection.config.providers[0]
            .defaults
            .response_format_json_object,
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

#[test]
fn catalog_validation_constructor_rejects_unsupported_capabilities() {
    let input = status(
        "profile-openai",
        "openai",
        ProviderApiFormat::OpenAiCompatible,
    );
    let projection = provider_status_to_runtime_config(&input).expect("ready provider projects");
    let catalog = ModelCatalog {
        providers: vec![ProviderCatalogEntry {
            provider_id: "openai".to_owned(),
            display_name: "OpenAI".to_owned(),
            provider_kind: ProviderKind::OpenAiCompatible,
            source: None,
            models: vec![ModelCatalogEntry {
                provider_id: "openai".to_owned(),
                model_id: "gpt-test".to_owned(),
                display_name: "GPT test".to_owned(),
                context_window_tokens: Some(128_000),
                max_output_tokens: Some(16_384),
                input_modalities: vec![ModelModality::Text],
                output_modalities: vec![ModelModality::Text],
                capabilities: ModelCapabilities {
                    supports_tools: false,
                    supports_streaming: true,
                    supports_json_mode: false,
                    supports_vision: false,
                    supports_image_input: false,
                    supports_audio_input: false,
                    supports_file_input: false,
                    supports_system_prompt: true,
                    ..Default::default()
                },
                cost: None,
                source: None,
                metadata: Default::default(),
            }],
            metadata: Default::default(),
        }],
    };

    let error = TaiyiChatModel::from_runtime_projection_with_catalog_validation(
        projection,
        TaiyiChatModelMetadata::new("openai", "gpt-test")
            .with_tools(true, None)
            .with_streaming(true, None)
            .with_max_context_units(Some(128_000)),
        &catalog,
    )
    .expect_err("unsupported catalog capabilities should reject");

    assert!(error.to_string().contains("catalog capability"));
}

#[test]
fn projects_provider_status_with_fallback_routes_to_runtime_config() {
    let mut input = status(
        "profile-openai",
        "openai",
        ProviderApiFormat::OpenAiCompatible,
    );
    input.fallback_routes = vec![
        ZenAgentFallbackRouteInput {
            profile_id: "profile-anthropic".to_owned(),
            provider_id: "anthropic".to_owned(),
            api_format: ProviderApiFormat::AnthropicCompatible,
            base_url: Some("https://api.anthropic.com".to_owned()),
            api_version: Some("2023-06-01".to_owned()),
            credential_env_names: vec!["ANTHROPIC_API_KEY".to_owned()],
            model: "claude-test".to_owned(),
            supports_tools: true,
            supports_streaming: true,
        },
        ZenAgentFallbackRouteInput {
            profile_id: "profile-static".to_owned(),
            provider_id: "static".to_owned(),
            api_format: ProviderApiFormat::Stub,
            base_url: None,
            api_version: None,
            credential_env_names: Vec::new(),
            model: "static-test".to_owned(),
            supports_tools: false,
            supports_streaming: false,
        },
    ];

    let projection = provider_status_to_runtime_config(&input)
        .expect("ready provider with fallbacks should project");

    assert_eq!(projection.config.providers.len(), 3);
    assert_eq!(projection.config.profiles.len(), 3);
    assert_eq!(
        projection.config.profiles[0].fallback_profile_ids,
        vec!["profile-anthropic".to_owned(), "profile-static".to_owned()]
    );
    assert_eq!(projection.config.profiles[1].id, "profile-anthropic");
    assert_eq!(
        projection.config.profiles[1].routes[0].provider_id,
        "anthropic"
    );
    assert_eq!(
        projection.config.profiles[1].routes[0].model.as_deref(),
        Some("claude-test")
    );
    assert_eq!(projection.provider_api_versions["anthropic"], "2023-06-01");
}

#[test]
fn rejects_fallback_route_with_empty_model_or_provider() {
    let mut input = status(
        "profile-openai",
        "openai",
        ProviderApiFormat::OpenAiCompatible,
    );
    input.fallback_routes = vec![ZenAgentFallbackRouteInput {
        profile_id: "profile-bad".to_owned(),
        provider_id: String::new(),
        api_format: ProviderApiFormat::OpenAiCompatible,
        base_url: Some("https://api.example.test/v1".to_owned()),
        api_version: None,
        credential_env_names: vec!["OPENAI_API_KEY".to_owned()],
        model: "gpt-fallback".to_owned(),
        supports_tools: true,
        supports_streaming: true,
    }];

    let error = provider_status_to_runtime_config(&input)
        .expect_err("empty fallback provider should reject");

    assert!(error.to_string().contains("fallback provider_id"));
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
        fallback_routes: Vec::new(),
    }
}
