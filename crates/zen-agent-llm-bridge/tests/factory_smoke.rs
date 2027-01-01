use std::collections::BTreeMap;

use taiyi_llm_config::{
    LlmCapabilities, LlmProviderConfig, LlmProviderCredentialConfig, LlmProviderKind,
    LlmProviderRequestDefaults,
};
use taiyi_llm_core::{LlmError, LlmRequest, LlmRequestMetadata};
use taiyi_llm_reliable::{LlmDriverFactory, LlmRoute};
use zen_agent_llm_bridge::factory::ZenAgentTaiyiDriverFactory;

#[tokio::test]
async fn builds_openai_anthropic_and_static_drivers() {
    let factory = ZenAgentTaiyiDriverFactory::new(vec![
        provider("openai", LlmProviderKind::OpenAiCompatible),
        provider("anthropic", LlmProviderKind::Anthropic),
        provider("static", LlmProviderKind::Static),
    ])
    .with_static_text_fixture("static", "hello from static");

    factory
        .build_driver(&LlmRoute::new("route-openai", "openai", "gpt-test"))
        .await
        .expect("openai route should build");
    factory
        .build_driver(&LlmRoute::new(
            "route-anthropic",
            "anthropic",
            "claude-test",
        ))
        .await
        .expect("anthropic route should build");

    let static_driver = factory
        .build_driver(&LlmRoute::new("route-static", "static", "static-test"))
        .await
        .expect("static route should build");
    let response = static_driver
        .complete(empty_request())
        .await
        .expect("static fixture should complete");
    assert_eq!(response.message.content.len(), 1);
}

#[tokio::test]
async fn unknown_provider_returns_unsupported_without_secret_leakage() {
    let factory = ZenAgentTaiyiDriverFactory::new(vec![LlmProviderConfig {
        credential: LlmProviderCredentialConfig::InlineSecret {
            value: "sk-live-secret".to_owned(),
        },
        ..provider("openai", LlmProviderKind::OpenAiCompatible)
    }]);

    let result = factory
        .build_driver(&LlmRoute::new("route-missing", "missing", "gpt-test"))
        .await;
    let error = match result {
        Ok(_) => panic!("unknown provider should reject"),
        Err(error) => error,
    };

    assert!(matches!(error, LlmError::Unsupported { .. }));
    let debug = format!("{factory:?}");
    assert!(!debug.contains("sk-live-secret"));
    assert!(debug.contains("REDACTED"));
}

fn provider(id: &str, kind: LlmProviderKind) -> LlmProviderConfig {
    LlmProviderConfig {
        id: id.to_owned(),
        kind,
        endpoint: Some("https://api.example.test/v1".to_owned()),
        default_model: Some("default-model".to_owned()),
        credential: LlmProviderCredentialConfig::None,
        capabilities: LlmCapabilities {
            text: true,
            tool_calling: true,
            json_object: false,
            streaming: false,
            vision: false,
        },
        defaults: LlmProviderRequestDefaults::default(),
    }
}

fn empty_request() -> LlmRequest {
    LlmRequest {
        messages: Vec::new(),
        system: None,
        tools: Vec::new(),
        response_format: None,
        temperature: None,
        max_tokens: None,
        metadata: LlmRequestMetadata {
            request_id: None,
            route_id: None,
            timeout_override_ms: None,
            total_timeout_ms: None,
            cancellation: None,
            tags: BTreeMap::new(),
            ..Default::default()
        },
        ..Default::default()
    }
}
