use taiyi_llm_catalog::{
    ModelCapabilities, ModelCatalog, ModelCatalogEntry, ModelCost, ModelModality,
    ProviderCatalogEntry, ProviderKind, TokenPrice, TokenPriceUnit,
};
use taiyi_llm_core::LlmUsage;

#[test]
fn estimates_single_request_cost_from_usage_when_catalog_has_prices() {
    let catalog = ModelCatalog {
        providers: vec![ProviderCatalogEntry {
            provider_id: "openai".to_owned(),
            display_name: "OpenAI".to_owned(),
            provider_kind: ProviderKind::OpenAiCompatible,
            source: None,
            models: vec![ModelCatalogEntry {
                provider_id: "openai".to_owned(),
                model_id: "gpt-4o-mini".to_owned(),
                display_name: "GPT-4o mini".to_owned(),
                context_window_tokens: Some(128_000),
                max_output_tokens: Some(16_384),
                input_modalities: vec![ModelModality::Text],
                output_modalities: vec![ModelModality::Text],
                capabilities: ModelCapabilities {
                    supports_tools: true,
                    supports_streaming: true,
                    supports_json_mode: true,
                    supports_vision: false,
                    supports_image_input: false,
                    supports_audio_input: false,
                    supports_file_input: false,
                    supports_system_prompt: true,
                    ..Default::default()
                },
                cost: Some(ModelCost {
                    input_token_price: Some(TokenPrice {
                        amount_microunits: 150_000,
                        currency: "USD".to_owned(),
                        unit: TokenPriceUnit::PerMillionTokens,
                    }),
                    output_token_price: Some(TokenPrice {
                        amount_microunits: 600_000,
                        currency: "USD".to_owned(),
                        unit: TokenPriceUnit::PerMillionTokens,
                    }),
                    effective_date: "2026-06-03".to_owned(),
                    source: None,
                    ..Default::default()
                }),
                source: None,
                metadata: Default::default(),
            }],
            metadata: Default::default(),
        }],
    };

    let usage = LlmUsage {
        input_tokens: Some(1_000),
        output_tokens: Some(500),
        total_tokens: Some(1_500),
        ..Default::default()
    };

    let estimate = zen_agent_llm_bridge::catalog::estimate_status_usage_cost(
        &catalog,
        "openai",
        "gpt-4o-mini",
        &usage,
    )
    .unwrap();

    assert_eq!(estimate.currency, "USD");
    assert!(estimate.total_cost_microunits > 0);
}

#[test]
fn estimates_stream_usage_cost_through_catalog_helper() {
    let catalog = ModelCatalog {
        providers: vec![ProviderCatalogEntry {
            provider_id: "openai".to_owned(),
            display_name: "OpenAI".to_owned(),
            provider_kind: ProviderKind::OpenAiCompatible,
            source: None,
            models: vec![ModelCatalogEntry {
                provider_id: "openai".to_owned(),
                model_id: "gpt-4o-mini".to_owned(),
                display_name: "GPT-4o mini".to_owned(),
                context_window_tokens: Some(128_000),
                max_output_tokens: Some(16_384),
                input_modalities: vec![ModelModality::Text],
                output_modalities: vec![ModelModality::Text],
                capabilities: ModelCapabilities {
                    supports_tools: true,
                    supports_streaming: true,
                    supports_json_mode: true,
                    supports_vision: false,
                    supports_image_input: false,
                    supports_audio_input: false,
                    supports_file_input: false,
                    supports_system_prompt: true,
                    ..Default::default()
                },
                cost: Some(ModelCost {
                    input_token_price: Some(TokenPrice {
                        amount_microunits: 150_000,
                        currency: "USD".to_owned(),
                        unit: TokenPriceUnit::PerMillionTokens,
                    }),
                    output_token_price: Some(TokenPrice {
                        amount_microunits: 600_000,
                        currency: "USD".to_owned(),
                        unit: TokenPriceUnit::PerMillionTokens,
                    }),
                    effective_date: "2026-06-03".to_owned(),
                    source: None,
                    ..Default::default()
                }),
                source: None,
                metadata: Default::default(),
            }],
            metadata: Default::default(),
        }],
    };

    let usage = zen_agent_llm_bridge::catalog::stream_usage_to_llm_usage(
        Some(1_000),
        Some(500),
        Some(1_500),
    );
    assert_eq!(usage.input_tokens, Some(1_000));
    assert_eq!(usage.output_tokens, Some(500));
    assert_eq!(usage.total_tokens, Some(1_500));

    let estimate = zen_agent_llm_bridge::catalog::estimate_stream_usage_cost(
        &catalog,
        "openai",
        "gpt-4o-mini",
        Some(1_000),
        Some(500),
        Some(1_500),
    )
    .unwrap();

    assert_eq!(estimate.currency, "USD");
    assert!(estimate.total_cost_microunits > 0);
}
