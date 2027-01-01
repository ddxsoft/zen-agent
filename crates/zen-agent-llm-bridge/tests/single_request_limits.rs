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
        Some(SingleRequestLimits::new(2048)?),
    )?;
    assert_eq!(model.effective_output_limit(None, Some(512))?, Some(512));
    assert_eq!(model.effective_output_limit(None, Some(4096))?, Some(2048));
    model.complete(request()).await?;
    let sent = primary.requests().await;
    assert_eq!(sent.len(), 1);
    let body: serde_json::Value = serde_json::from_slice(&sent[0].body)?;
    assert_eq!(
        body["max_tokens"],
        model.effective_output_limit(None, None)?.unwrap()
    );
    Ok(())
}

#[test]
fn anthropic_default_yields_to_an_explicit_request() -> Result<()> {
    let mut route = status("http://localhost".into(), "http://localhost".into());
    route.api_format = ProviderApiFormat::AnthropicCompatible;
    let model = TaiyiChatModel::from_runtime_projection(
        provider_status_to_runtime_config(&route)?,
        TaiyiChatModelMetadata::new("test", "test-model"),
    )?;
    assert_eq!(model.effective_output_limit(None, None)?, Some(1024));
    assert_eq!(model.effective_output_limit(None, Some(2048))?, Some(2048));
    Ok(())
}

#[test]
fn zero_token_budget_is_refused_before_dispatch() {
    assert!(SingleRequestLimits::new(0).is_err());
}

#[tokio::test]
async fn team_bounded_attempt_uses_one_send_and_the_reserved_output_cap() -> Result<()> {
    let primary = TestHttpServer::spawn(vec![
        HttpResponseSpec::json(503, r#"{"error":{"message":"temporary"}}"#),
        HttpResponseSpec::json(200, r#"{"choices":[{"message":{"role":"assistant","content":"ok"}}],"usage":{"prompt_tokens":10,"completion_tokens":2,"total_tokens":12}}"#),
    ]).await?;
    let fallback = TestHttpServer::spawn(vec![HttpResponseSpec::json(
        200,
        r#"{"choices":[{"message":{"role":"assistant","content":"must not fallback"}}]}"#,
    )])
    .await?;
    let projection =
        provider_status_to_runtime_config(&status(primary.base_url(), fallback.base_url()))?;
    // Normal local mode still has its SDK recovery policy; the bounded method
    // must choose a separate single-send driver without environment switches.
    let model = TaiyiChatModel::from_runtime_projection_with_timeout(
        projection,
        TaiyiChatModelMetadata::new("test", "test-model"),
        2000,
    )?;
    assert!(model.supports_bounded_attempts());
    assert_eq!(model.effective_output_limit(None, None)?, None);
    assert_eq!(model.effective_output_limit(None, Some(17))?, Some(17));
    let route = zen_agent_ports::ModelRouteDescriptor::from_metadata(model.capability_metadata());
    let first = zen_agent_ports::ModelAttemptContext::for_route("turn", "call", 1, 1, None, &route);
    assert!(model
        .complete_bounded_attempt(request(), &first, 17)
        .await
        .is_err());
    assert_eq!(primary.requests().await.len(), 1);
    assert!(fallback.requests().await.is_empty());
    let second =
        zen_agent_ports::ModelAttemptContext::for_route("turn", "call", 2, 1, None, &route);
    let result = model
        .complete_bounded_attempt(request(), &second, 17)
        .await?;
    assert_eq!(result.usage.unwrap().total_tokens, Some(12));
    let sent = primary.requests().await;
    assert_eq!(sent.len(), 2);
    for request in sent {
        let body: serde_json::Value = serde_json::from_slice(&request.body)?;
        assert_eq!(body["max_tokens"], 17);
    }
    assert!(fallback.requests().await.is_empty());
    Ok(())
}
