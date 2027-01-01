use super::*;
use axum::{
    extract::{ConnectInfo, State},
    http::{HeaderMap, StatusCode},
    routing::post,
    Json, Router,
};
use std::{
    net::SocketAddr,
    sync::atomic::{AtomicBool, Ordering},
};

fn primary_status(url: &str) -> ResolvedProviderStatus {
    let mut status = ResolvedChatModelConfig::stub_default().provider_status();
    status.provider = "openai-compatible".into();
    status.api_format = "openai_compatible".into();
    status.active_model = "global".into();
    status.base_url = Some(url.into());
    status
}

fn openai(url: &str, key: &str) -> Result<ConfiguredChatModel> {
    OpenAiCompatibleChatModel::new(
        url.into(),
        "global".into(),
        key.into(),
        StdDuration::from_secs(2),
    )
    .map(ConfiguredChatModel::OpenAiCompatible)
}

fn bound_attempt(
    model: &SwitchableChatModel,
    n: u32,
    generation: u32,
) -> Result<ModelAttemptContext> {
    let route = model.primary_route();
    let mut attempt = ModelAttemptContext::for_route("turn", "call", n, generation, None, &route);
    attempt.approved_route_fingerprint = model.delegated_route_fingerprint(None)?;
    assert!(attempt.approved_route_fingerprint.is_some());
    Ok(attempt)
}

#[tokio::test]
async fn bound_primary_rebuild_refuses_removed_scope_with_same_global_endpoint() -> Result<()> {
    let url = "http://localhost";
    let model = SwitchableChatModel::new(
        openai(url, "global-key")?,
        primary_status(url),
        Default::default(),
    );
    let scope = zen_agent_ports::ModelRouteScope {
        session_id: Some("s".into()),
        project_id: Some("p".into()),
        ..Default::default()
    };
    zen_agent_ports::with_model_route_scope(scope, async {
        for key in ["session:s", "project:p"] {
            model.set_scoped_model(key, openai(url, "local-key")?, primary_status(url))?;
            let attempt = bound_attempt(&model, 3, 1)?;
            model.model_for_attempt(&attempt)?;
            let mut dispatch = ModelDispatch {
                authorize: Some(Box::pin(async {
                    model.clear_scoped_model(key)?;
                    Ok(())
                })),
                on_dispatch: Some(Box::pin(async { panic!("confirmed a removed scope") })),
                ..Default::default()
            };
            let rejected = model.admit_dispatch(&attempt, &mut dispatch).await.err();
            assert_eq!(
                rejected.unwrap().to_string(),
                "subagent.model_route_unavailable"
            );
            model.set_scoped_model(key, openai(url, "local-key")?, primary_status(url))?;
            model.model_for_attempt(&attempt)?;
            model.clear_scoped_model(key)?;
        }
        Ok(())
    })
    .await
}

async fn reply(
    State(reject_first): State<Arc<AtomicBool>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let model = body["model"].as_str().unwrap();
    match model {
        "global" => assert!(headers["authorization"] == "Bearer global-key"),
        "scoped" => {
            assert!(headers["x-api-key"] == "scoped-key");
            assert!(headers["anthropic-version"] == "2023-06-01");
        }
        "taiyi" => {
            assert!(headers["authorization"] == "Bearer local-key");
            if reject_first.swap(false, Ordering::SeqCst) {
                return Err(StatusCode::UNAUTHORIZED);
            }
        }
        _ => panic!("unexpected provider"),
    }
    if model != "taiyi" {
        assert!(body["max_tokens"] == 48);
    }
    let connection = format!("{model}@{peer}");
    Ok(Json(serde_json::json!({
        "choices": [{"message": {"content": connection}}],
        "content": [{"type": "text", "text": connection}]
    })))
}

async fn provider() -> Result<(String, tokio::task::JoinHandle<std::io::Result<()>>)> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}", listener.local_addr()?);
    let app = Router::new()
        .route("/chat/completions", post(reply))
        .route("/v1/messages", post(reply))
        .with_state(Arc::new(AtomicBool::new(true)))
        .into_make_service_with_connect_info::<SocketAddr>();
    let server = tokio::spawn(async move { axum::serve(listener, app).await });
    Ok((url, server))
}

async fn send(
    model: &SwitchableChatModel,
    n: u32,
    generation: u32,
    cap: Option<u32>,
) -> Result<String> {
    let attempt = bound_attempt(model, n, generation)?;
    let request = ChatCompletionRequest {
        messages: vec![ModelMessage::user("test")],
        tools: vec![],
    };
    let dispatch = ModelDispatch {
        max_output_tokens: cap,
        frozen_output_limit: Some(model.effective_output_limit(None, cap)?),
        ..Default::default()
    };
    let result = model
        .complete_attempt_with_dispatch(request, &attempt, dispatch)
        .await?;
    match result.completion.outcome {
        ChatCompletionOutcome::FinalAssistantMessage { assistant_message } => {
            Ok(assistant_message.content)
        }
        _ => anyhow::bail!("expected a connection identifier"),
    }
}

#[tokio::test]
async fn bound_primary_rebuild_replaces_only_the_retry_connection() -> Result<()> {
    async fn check(model: &SwitchableChatModel) -> Result<()> {
        let connection = |n, generation| send(model, n, generation, Some(48));
        let first = connection(1, 0).await?;
        assert_eq!(first, connection(2, 0).await?);
        let rebuilt = connection(3, 1).await?;
        assert!(rebuilt.starts_with(&format!("{}@", model.model_label())));
        assert_ne!(first, rebuilt);
        // A summarizer starts at generation one and keeps the original pool.
        assert_eq!(first, connection(1, 1).await?);
        Ok(())
    }

    let (url, server) = provider().await?;
    let model = SwitchableChatModel::new(
        openai(&url, "global-key")?,
        primary_status(&url),
        Default::default(),
    );
    let global_limit = model.effective_output_limit(None, None)?;
    assert_eq!(global_limit, None);
    check(&model).await?;

    let mut status = primary_status(&url);
    status.provider = "anthropic".into();
    status.api_format = "anthropic_compatible".into();
    status.active_model = "scoped".into();
    status.api_version = Some("2023-06-01".into());
    let scoped = AnthropicCompatibleChatModel::new(
        url,
        "scoped".into(),
        "scoped-key".into(),
        "2023-06-01".into(),
        StdDuration::from_secs(2),
    )?;
    model.set_scoped_model(
        "profile:selected",
        ConfiguredChatModel::AnthropicCompatible(scoped),
        status,
    )?;
    let scope = zen_agent_ports::ModelRouteScope {
        profile_id: Some("selected".into()),
        ..Default::default()
    };
    zen_agent_ports::with_model_route_scope(scope, async {
        assert_eq!(model.effective_output_limit(None, None)?, Some(1024));
        assert_eq!(model.effective_output_limit(None, Some(2048))?, Some(2048));
        // The binding is current, but the budget belongs to the global adapter.
        let attempt = bound_attempt(&model, 1, 0)?;
        let mut stale = ModelDispatch {
            frozen_output_limit: Some(global_limit),
            on_dispatch: Some(Box::pin(async { panic!("confirmed a stale output limit") })),
            ..Default::default()
        };
        let refused = model.admit_dispatch(&attempt, &mut stale).await.err();
        assert_eq!(
            refused.unwrap().to_string(),
            "subagent.model_route_unavailable"
        );
        check(&model).await
    })
    .await?;
    server.abort();
    Ok(())
}

#[tokio::test]
async fn bound_primary_rebuild_resets_taiyi_driver_with_local_credentials() -> Result<()> {
    let (url, server) = provider().await?;
    let mut status = primary_status(&url);
    status.active_model = "taiyi".into();
    let bound = build_taiyi_chat_model_from_provider_status_with_secret(
        &status,
        Some(zeroize::Zeroizing::new("local-key".into())),
    )?;
    let model = SwitchableChatModel::new(bound, status, Default::default());
    // An auth rejection suppresses this route in the original reliable driver.
    let rejected = send(&model, 1, 0, None).await.unwrap_err();
    assert!(rejected
        .downcast_ref::<NormalizedProviderError>()
        .is_some_and(|e| e.category == "auth_rejected"));
    assert!(send(&model, 2, 0, None).await.is_err());
    send(&model, 3, 1, None).await?;
    send(&model, 3, 1, Some(48)).await?;
    assert!(send(&model, 1, 1, None).await.is_err());
    server.abort();
    Ok(())
}
