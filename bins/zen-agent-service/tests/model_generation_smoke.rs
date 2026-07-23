use std::time::Duration;

use zen_agent_adapters::StubChatModel;
use zen_agent_domain::{ChatCompletionOutcome, ChatCompletionRequest, ModelMessage};
use zen_agent_ports::{ChatModelPort, ModelAttemptContext, ModelRouteDescriptor};
use zen_agent_service::config::ResolvedChatModelConfig;
use zen_agent_service::grpc::{ConfiguredChatModel, SwitchableChatModel};

#[tokio::test]
async fn request_scoped_fallback_generation_does_not_mutate_global_provider() -> anyhow::Result<()>
{
    let config = ResolvedChatModelConfig::stub_default();
    let primary = config.provider_status();
    let mut fallback = primary.clone();
    fallback.active_model = "fallback-stub".to_owned();
    fallback.timeout_secs = 7;
    fallback.stream_idle_timeout_secs = 3;
    let mut reliability = config.reliability().clone();
    reliability.policy.fallback_enabled = true;
    reliability.fallback_routes = vec![fallback.clone()];

    let model = SwitchableChatModel::new(
        ConfiguredChatModel::Stub(StubChatModel),
        primary,
        reliability,
    );
    let global_before = model.capability_metadata();
    let route = ModelRouteDescriptor::from_provider_status(
        "fallback-0",
        fallback.provider.clone(),
        fallback.active_model.clone(),
        fallback.tool_calls,
        fallback.streaming,
        fallback.max_context_units,
        Duration::from_secs(fallback.timeout_secs),
        Duration::from_secs(fallback.stream_idle_timeout_secs),
    );
    let attempt = ModelAttemptContext::for_route("turn-1", "call-1", 3, 1, Some(0), &route);

    let result = model
        .complete_attempt(
            ChatCompletionRequest {
                messages: vec![ModelMessage::user("hello")],
                tools: Vec::new(),
            },
            &attempt,
        )
        .await?;

    assert_eq!(model.capability_metadata(), global_before);
    assert_eq!(attempt.provider_generation, 1);
    assert_eq!(attempt.fallback_route_index, Some(0));
    assert_eq!(attempt.request_timeout, Duration::from_secs(7));
    assert_eq!(attempt.stream_idle_timeout, Duration::from_secs(3));
    assert!(matches!(
        result.outcome,
        ChatCompletionOutcome::FinalAssistantMessage { assistant_message }
            if assistant_message.content == "stub-echo: hello"
    ));
    assert!(model.reliability_policy().fallback_enabled);
    assert_eq!(model.fallback_routes().len(), 1);
    Ok(())
}

#[test]
fn generic_route_defaults_are_bounded_and_policy_fallback_is_off() {
    let model = StubChatModel;
    let route = model.primary_route();

    assert_eq!(route.request_timeout, Duration::from_secs(30));
    assert_eq!(route.stream_idle_timeout, Duration::from_secs(30));
    assert!(!model.reliability_policy().fallback_enabled);
    assert!(model.fallback_routes().is_empty());
}
