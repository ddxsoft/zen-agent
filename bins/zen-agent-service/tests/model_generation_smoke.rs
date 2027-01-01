use std::time::Duration;

use axum::{routing::post, Json, Router};
use zen_agent_adapters::{OpenAiCompatibleChatModel, StubChatModel};
use zen_agent_domain::{ChatCompletionOutcome, ChatCompletionRequest, ModelMessage};
use zen_agent_ports::{ChatModelPort, ModelAttemptContext, ModelRouteDescriptor};
use zen_agent_service::config::ResolvedChatModelConfig;
use zen_agent_service::grpc::{ConfiguredChatModel, SwitchableChatModel};

#[tokio::test]
async fn research_binds_the_selected_profile_even_when_model_names_match() -> anyhow::Result<()> {
    let config = ResolvedChatModelConfig::stub_default();
    let stub = ConfiguredChatModel::Stub(StubChatModel);
    let model = SwitchableChatModel::new(
        stub.clone(),
        config.provider_status(),
        config.reliability().clone(),
    );
    let scope = zen_agent_ports::ModelRouteScope {
        profile_id: Some("selected".into()),
        ..Default::default()
    };
    zen_agent_ports::with_model_route_scope(scope, async {
        let mut status = config.provider_status();
        status.base_url = Some("https://a.example.org".into());
        model.set_scoped_model("profile:selected", stub.clone(), status.clone())?;
        model.validate_resume_route().await?;
        let route = model.primary_route();
        let fingerprint = model.research_route_fingerprint()?.unwrap();
        status.base_url = Some("https://b.example.org".into());
        model.set_scoped_model("profile:selected", stub, status)?;
        assert_eq!(model.primary_route(), route);
        assert_ne!(model.research_route_fingerprint()?.unwrap(), fingerprint);
        model.clear_scoped_model("profile:selected")?;
        assert!(model.validate_resume_route().await.is_err());
        Ok(())
    })
    .await
}

#[tokio::test]
async fn final_dispatch_rejects_same_name_endpoint_switched_during_authorization(
) -> anyhow::Result<()> {
    let config = ResolvedChatModelConfig::stub_default();
    let stub = ConfiguredChatModel::Stub(StubChatModel);
    let model = SwitchableChatModel::new(
        stub.clone(),
        config.provider_status(),
        config.reliability().clone(),
    );
    let scope = zen_agent_ports::ModelRouteScope {
        profile_id: Some("selected".into()),
        ..Default::default()
    };
    zen_agent_ports::with_model_route_scope(scope, async {
        let mut status = config.provider_status();
        status.base_url = Some("https://original.example.org".into());
        model.set_scoped_model("profile:selected", stub.clone(), status.clone())?;
        let mut attempt =
            ModelAttemptContext::for_route("turn", "call", 1, 0, None, &model.primary_route());
        attempt.approved_route_fingerprint = model.research_route_fingerprint()?;
        let authorize = async {
            status.base_url = Some("https://replacement.example.org".into());
            model.set_scoped_model("profile:selected", stub, status)?;
            assert_eq!(model.primary_route(), attempt.route);
            Ok(())
        };
        let error = model
            .complete_authorized_bounded_attempt(
                ChatCompletionRequest {
                    messages: vec![ModelMessage::user("synthetic")],
                    tools: vec![],
                },
                &attempt,
                64,
                Box::pin(authorize),
            )
            .await
            .unwrap_err();
        assert_eq!(error.to_string(), "subagent.model_route_unavailable");
        Ok(())
    })
    .await
}

#[tokio::test]
async fn missing_profile_blocks_fallback_before_dispatch_evidence() -> anyhow::Result<()> {
    let config = ResolvedChatModelConfig::stub_default();
    let stub = ConfiguredChatModel::Stub(StubChatModel);
    let mut reliability = config.reliability().clone();
    reliability.fallback_routes.push(config.provider_status());
    let mut fallback = config.provider_status();
    fallback.provider = "anthropic".into();
    fallback.api_format = "anthropic_compatible".into();
    fallback.api_version = Some("2023-06-01".into());
    fallback.base_url = Some("http://localhost".into());
    fallback.api_key_env = Some("ZEN_TEST_MISSING_FALLBACK_KEY".into());
    reliability.fallback_routes.push(fallback);
    let model = SwitchableChatModel::new(stub.clone(), config.provider_status(), reliability);
    let scope = zen_agent_ports::ModelRouteScope {
        profile_id: Some("selected".into()),
        ..Default::default()
    };
    zen_agent_ports::with_model_route_scope(scope, async {
        model.set_scoped_model("profile:selected", stub, config.provider_status())?;
        assert_eq!(model.effective_output_limit(None, None)?, None);
        let cap = zen_agent_service::config::single_request_output_tokens()?;
        assert_eq!(
            model.effective_output_limit(Some(1), None)?,
            Some(cap.unwrap_or(1024))
        );
        assert_eq!(
            model.effective_output_limit(Some(1), Some(64))?,
            Some(cap.unwrap_or(64).min(64))
        );
        assert!(model.effective_output_limit(Some(2), None).is_err());
        let route = model.fallback_routes().remove(0);
        let mut attempt = ModelAttemptContext::for_route("turn", "call", 1, 1, Some(0), &route);
        attempt.approved_route_fingerprint = model.delegated_route_fingerprint(Some(0))?;
        model.clear_scoped_model("profile:selected")?;
        assert!(model.effective_output_limit(None, None).is_err());
        assert!(model.effective_output_limit(Some(0), None).is_err());
        let request = ChatCompletionRequest {
            messages: vec![ModelMessage::user("synthetic")],
            tools: vec![],
        };
        let mut dispatched = 0;
        for streaming in [false, true] {
            let record: zen_agent_ports::ModelDispatchAuthorization<'_> = Box::pin(async {
                dispatched += 1;
                Ok(())
            });
            let dispatch = zen_agent_ports::ModelDispatch {
                on_dispatch: Some(record),
                ..Default::default()
            };
            let refused = if streaming {
                model
                    .stream_attempt_with_dispatch(request.clone(), &attempt, dispatch)
                    .await
                    .err()
            } else {
                model
                    .complete_attempt_with_dispatch(request.clone(), &attempt, dispatch)
                    .await
                    .err()
            };
            assert_eq!(
                refused.unwrap().to_string(),
                "subagent.model_route_unavailable"
            );
        }
        assert_eq!(dispatched, 0);
        Ok(())
    })
    .await
}

#[tokio::test]
async fn switchable_configured_model_preserves_attempt_usage() -> anyhow::Result<()> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new().route(
                "/chat/completions",
                post(|| async {
                    Json(serde_json::json!({
                        "choices": [{"message": {"content": "done"}}],
                        "usage": {
                            "prompt_tokens": 11,
                            "completion_tokens": 7,
                            "total_tokens": 18
                        }
                    }))
                }),
            ),
        )
        .await
    });
    let configured = ConfiguredChatModel::OpenAiCompatible(OpenAiCompatibleChatModel::new(
        format!("http://{address}"),
        "test-model".to_owned(),
        "test-key".to_owned(),
        Duration::from_secs(2),
    )?);
    let config = ResolvedChatModelConfig::stub_default();
    let model = SwitchableChatModel::new(
        configured,
        config.provider_status(),
        config.reliability().clone(),
    );
    let route = ModelRouteDescriptor::from_provider_status(
        "primary",
        "openai-compatible",
        "test-model",
        true,
        false,
        Some(8_000),
        Duration::from_secs(2),
        Duration::from_secs(2),
    );
    let attempt = ModelAttemptContext::for_route("turn", "call", 1, 0, None, &route);

    let completed = model
        .complete_attempt_with_usage(
            ChatCompletionRequest {
                messages: vec![ModelMessage::user("hello")],
                tools: Vec::new(),
            },
            &attempt,
        )
        .await?;
    server.abort();

    assert_eq!(
        completed.usage,
        Some(zen_agent_ports::NormalizedProviderUsage {
            input_tokens: Some(11),
            output_tokens: Some(7),
            total_tokens: Some(18),
        })
    );
    Ok(())
}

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
