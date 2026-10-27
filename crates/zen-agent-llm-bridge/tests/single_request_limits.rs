use anyhow::Result;
use zen_agent_domain::{ChatCompletionRequest, ModelMessage, ProviderApiFormat};
use zen_agent_llm_bridge::config::{
    provider_status_to_runtime_config, ZenAgentFallbackRouteInput, ZenAgentProviderStatusInput,
};
use zen_agent_llm_bridge::model::{SingleRequestLimits, TaiyiChatModel, TaiyiChatModelMetadata};
use zen_agent_ports::ChatModelPort;
mod support;
use support::{HttpResponseSpec, TestHttpServer};

fn status(primary: String, fallback: String) -> ZenAgentProviderStatusInput {
    ZenAgentProviderStatusInput {
        profile_id: "primary".into(),
        provider_id: "primary".into(),
        api_format: ProviderApiFormat::OpenAiCompatible,
        base_url: Some(primary),
        api_version: None,
        credential_ref: None,
        credential_env_names: vec![],
        active_model: "test-model".into(),
        supports_tools: false,
        supports_streaming: false,
        max_context_units: Some(32768),
        readiness_state: "ready".into(),
        trust_state: "trusted".into(),
        fallback_routes: vec![ZenAgentFallbackRouteInput {
            profile_id: "fallback".into(),
            provider_id: "fallback".into(),
            api_format: ProviderApiFormat::OpenAiCompatible,
            base_url: Some(fallback),
            api_version: None,
            credential_env_names: vec![],
            model: "fallback-model".into(),
            supports_tools: false,
            supports_streaming: false,
        }],
    }
}
fn request() -> ChatCompletionRequest {
    ChatCompletionRequest {
        messages: vec![ModelMessage::user("fixed research data")],
        tools: vec![],
    }
}

#[tokio::test]
async fn one_request_budget_stops_sdk_retry_and_fallback() -> Result<()> {
    let primary = TestHttpServer::spawn(vec![
        HttpResponseSpec::json(503, r#"{"error":{"message":"temporary"}}"#),
        HttpResponseSpec::json(
            200,
            r#"{"choices":[{"message":{"role":"assistant","content":"must not retry"}}]}"#,
        ),
    ])
    .await?;
    let fallback = TestHttpServer::spawn(vec![HttpResponseSpec::json(
        200,
        r#"{"choices":[{"message":{"role":"assistant","content":"must not fallback"}}]}"#,
    )])
    .await?;
    let projection =
        provider_status_to_runtime_config(&status(primary.base_url(), fallback.base_url()))?;
    let model = TaiyiChatModel::from_runtime_projection_with_limits(
        projection,
        TaiyiChatModelMetadata::new("test", "test-model"),
        2000,
        Some(SingleRequestLimits::new(4096)?),
    )?;
    let route = zen_agent_ports::ModelRouteDescriptor::from_metadata(model.capability_metadata());
    let attempt =
        zen_agent_ports::ModelAttemptContext::for_route("turn", "call", 1, 0, None, &route);
    assert!(model
        .complete_attempt_with_usage(request(), &attempt)
        .await
        .is_err());
    let sent = primary.requests().await;
    assert_eq!(sent.len(), 1, "SDK must not retry a failed paid request");
    assert!(
        fallback.requests().await.is_empty(),
        "fallback must not spend a second request"
    );
    let body: serde_json::Value = serde_json::from_slice(&sent[0].body)?;
    assert_eq!(body["max_tokens"], 4096);
    Ok(())
}

#[tokio::test]
async fn one_request_success_enforces_provider_output_token_cap() -> Result<()> {
    let primary = TestHttpServer::spawn(vec![HttpResponseSpec::json(
        200,
        r#"{"choices":[{"message":{"role":"assistant","content":"bounded result"}}]}"#,
    )])
    .await?;
    let projection =
        provider_status_to_runtime_config(&status(primary.base_url(), primary.base_url()))?;
    let model = TaiyiChatModel::from_runtime_projection_with_limits(
        projection,
        TaiyiChatModelMetadata::new("test", "test-model"),
        2000,
        Some(SingleRequestLimits::new(1024)?),
    )?;
    model.complete(request()).await?;
    let sent = primary.requests().await;
    assert_eq!(sent.len(), 1);
    let body: serde_json::Value = serde_json::from_slice(&sent[0].body)?;
    assert_eq!(body["max_tokens"], 1024);
    Ok(())
}

#[test]
fn zero_token_budget_is_refused_before_dispatch() {
    assert!(SingleRequestLimits::new(0).is_err());
}
