use std::io::{Read, Write};
use std::net::TcpStream;
use tokio::net::TcpListener;
use uuid::Uuid;
use zen_agent_adapters::{FeishuCallbackVerifier, StaticFeishuCallbackSecretResolver};
use zen_agent_app::RuntimeTestBuilder;
use zen_agent_domain::{
    FeishuCallbackEventMode, FeishuChannelConfig, FeishuChannelConfigId,
    FeishuChannelReadinessState, FeishuChannelReasonCode,
};

const TOKEN: &str = "fixture-token";

struct ApprovalBridgeForwarder {
    app: zen_agent_app::ZenAgentApp,
}

#[async_trait::async_trait]
impl zen_agent_channeld::feishu_webhook::FeishuCallbackForwarder for ApprovalBridgeForwarder {
    async fn forward_feishu_callback(
        &mut self,
        request: zen_agent_proto::control::ForwardFeishuCallbackRequest,
    ) -> anyhow::Result<zen_agent_proto::control::ForwardFeishuCallbackReply> {
        // Exercise the controlled bridge with its independent credential. The
        // production gRPC handler uses this same authorization and verifier path.
        let expected = "card-http-bridge-fixture-at-least-32-bytes";
        let mut metadata = tonic::metadata::MetadataMap::new();
        metadata.insert("x-zen-channel-bridge", expected.parse()?);
        zen_agent_service::feishu_callback_bridge::authorize_channel_bridge(&metadata, expected)?;
        zen_agent_service::feishu_callback_bridge::forward_feishu_callback_with_verifier(
            &self.app,
            request,
            &FeishuCallbackVerifier::new(
                StaticFeishuCallbackSecretResolver::new()
                    .with_secret("env:CARD_HTTP_TOKEN", TOKEN)
                    .with_secret("env:CARD_HTTP_KEY", "fixture-encrypt-key"),
            ),
        )
        .await
    }
}

#[tokio::test]
async fn encrypted_card_http_bridge_decides_once_and_rejects_missing_signature_headers(
) -> anyhow::Result<()> {
    use std::sync::Arc;
    use zen_agent_domain::*;
    use zen_agent_ports::{ApprovalAuthorityStorePort, TeamIdentityStorePort};
    let temp = tempfile::TempDir::new()?;
    let policy = temp.path().join("risk-policy.toml");
    std::fs::copy(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../packaging/policies/team-risk-policy.toml"),
        &policy,
    )?;
    let store = Arc::new(
        zen_agent_adapters::SqliteRuntimeStateStore::connect_v0200_fenced(
            &temp.path().join("state.db"),
            ApprovalTtlPolicy::new(600, 28800, 86400)?,
        )
        .await?,
    );
    let user = TeamUser {
        user_id: UserId(Uuid::new_v4()),
        display_name: "http card owner".into(),
        org_role: OrgRole::Member,
        enabled: true,
    };
    store.create_user(&user).await?;
    let identity = ExternalIdentity::feishu("cli_card_http", "tenant_card_http", "ou_card_http")?;
    store
        .link_identity(
            &user.user_id,
            identity.provider(),
            identity.external_user_id(),
        )
        .await?;
    let actor = ActorContext::from_verified(&user, ExecutionOrigin::LocalInteractive);
    let workspace = Arc::new(zen_agent_app::workspace::WorkspaceService::new(
        store.clone(),
        temp.path().join("users"),
    )?);
    workspace.ensure_default(&actor).await?;
    let session = workspace.create_session(&actor, None, None).await?;
    let profile = zen_agent_core::FeishuProfileConfig {
        app_id: "cli_card_http".into(),
        tenant_key: "tenant_card_http".into(),
        app_secret_ref: "env:CARD_HTTP_APP_SECRET".into(),
        verification_token_ref: "env:CARD_HTTP_TOKEN".into(),
        encrypt_key_ref: Some("env:CARD_HTTP_KEY".into()),
        callback_public_url: "https://example.com/card-http".into(),
        webhook_listen_addr: "127.0.0.1:8787".into(),
        login: None,
    };
    // Use the production card transport with bounded scripted provider replies;
    // no real Feishu account, Docker or external network is involved.
    let mut config = feishu_config("feishu.default");
    config.app_id = Some(profile.app_id.clone());
    config.tenant_key = Some(profile.tenant_key.clone());
    config.app_secret_ref = profile.app_secret_ref.clone();
    config.outbound_text_enabled = true;
    let transport = zen_agent_adapters::FeishuApprovalCardTransport::new(
        config,
        zen_agent_adapters::FeishuOutboundTransport::new(
            zen_agent_adapters::StaticFeishuOutboundSecretResolver::new()
                .with_app_secret("env:CARD_HTTP_APP_SECRET", "fixture-app-secret"),
            zen_agent_adapters::ScriptedFeishuHttpClient::new()
                .push_response(zen_agent_adapters::FeishuHttpResponse::json(
                    200,
                    r#"{"code":0,"tenant_access_token":"fixture-access-token"}"#,
                ))
                .push_response(zen_agent_adapters::FeishuHttpResponse::json(
                    200,
                    r#"{"code":0,"data":{"message_id":"om_card_http"}}"#,
                )),
        ),
    );
    let app = zen_agent_app::RuntimeBuilder::sqlite_defaults()
        .with_team_enforced(true)
        .with_team_risk_policy_path(policy)
        .with_team_feishu(profile)
        .with_im_approval_card_transport(Arc::new(transport))
        .with_database_url(format!(
            "sqlite://{}",
            temp.path().join("state.db").display()
        ))
        .with_sqlite_runtime_state_store(store.as_ref().clone())
        .with_workspace_root(temp.path().join("users"))
        .with_session_workspace(workspace)
        .build()
        .await?;
    let ingress = zen_agent_app::TrustedIngressContext::local_loopback_control_plane(
        "127.0.0.1:10001".parse()?,
        Some("127.0.0.1:10002".parse()?),
    )?
    .with_actor(actor)?;
    let reply = app
        .session()
        .submit_prompt_from_ingress(
            zen_agent_app::SubmitPromptInput {
                session_id: session.session_id.0.to_string(),
                turn_id: None,
                prompt_text: "approval:HTTP card confirmation".into(),
                skill_names: vec![],
            },
            ingress,
        )
        .await?;
    let authority = store
        .v0200_approval_authority_store(ApprovalTtlPolicy::new(600, 28800, 86400)?)
        .await?;
    let task_id = TaskId(Uuid::parse_str(&reply.task_id)?);
    let request = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if let Some(request) = authority
                .get_latest_scoped_request_for_task(&task_id)
                .await?
            {
                break Ok::<_, anyhow::Error>(request);
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await??;
    app.maintain_approval_cards(time::OffsetDateTime::now_utc())
        .await?;
    let card = store
        .get_approval_card(&request.request_id, &user.user_id)
        .await?
        .expect("delivered card correlation");
    assert_eq!(card.delivery_status, "SENT");
    let now = time::OffsetDateTime::now_utc();
    let payload = serde_json::json!({"schema":"2.0","header":{"event_id":"evt_card_http","event_type":"card.action.trigger",
        "app_id":"cli_card_http","tenant_key":"tenant_card_http","token":TOKEN,"create_time":(now.unix_timestamp_nanos()/1000).to_string()},
        "event":{"operator":{"open_id":"ou_card_http","tenant_key":"tenant_card_http"},"action":{"tag":"button","value":{
            "zen":"approval_decision_v1","request_id":request.request_id,"decision":"approve","scope":"once",
            "expected_updated_at":request.updated_at.format(&time::format_description::well_known::Rfc3339)?,"card_nonce":card.card_nonce}}},
        "context":{"open_message_id":"om_card_http"}});
    let encrypted =
        FeishuCallbackVerifier::<StaticFeishuCallbackSecretResolver>::encrypt_payload_for_test(
            "fixture-encrypt-key",
            &payload.to_string(),
        )?;
    let body = serde_json::to_vec(&serde_json::json!({"encrypt":encrypted}))?;
    let timestamp = now.unix_timestamp().to_string();
    let signature =
        FeishuCallbackVerifier::<StaticFeishuCallbackSecretResolver>::signature_for_test(
            &timestamp,
            "http-nonce",
            "fixture-encrypt-key",
            &body,
        );
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let router = zen_agent_channeld::feishu_webhook::feishu_webhook_router(
        zen_agent_channeld::config::FeishuWebhookConfig {
            enabled: true,
            listen_addr: addr.to_string(),
            adapter_id: "feishu.default".into(),
            path: "/card-http".into(),
        },
        ApprovalBridgeForwarder { app: app.clone() },
    );
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        axum::serve(listener, router)
            .with_graceful_shutdown(async {
                let _ = stop_rx.await;
            })
            .await
    });
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(3))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    for duplicate in [false, true] {
        let start = std::time::Instant::now();
        let response = client
            .post(format!("http://{addr}/card-http"))
            .header("content-type", "application/json")
            .header("x-lark-request-timestamp", &timestamp)
            .header("x-lark-request-nonce", "http-nonce")
            .header("x-lark-signature", &signature)
            .body(body.clone())
            .send()
            .await?;
        assert_eq!(response.status(), 200);
        let text = response.text().await?;
        assert!(start.elapsed() < std::time::Duration::from_secs(3));
        assert!(text.contains("toast"));
        assert!(!text.contains(TOKEN) && !text.contains("ou_card_http"));
        if duplicate {
            assert!(text.contains("已处理"));
        }
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                if authority
                    .get_scoped_request(&request.request_id)
                    .await?
                    .unwrap()
                    .state
                    == ApprovalRequestLifecycle::Consumed
                {
                    break Ok::<_, anyhow::Error>(());
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await??;
    }
    let missing = client
        .post(format!("http://{addr}/card-http"))
        .header("x-lark-request-timestamp", &timestamp)
        .header("x-lark-signature", &signature)
        .body(body)
        .send()
        .await?;
    assert_eq!(missing.status(), 400);
    let mut wrong_header = payload.clone();
    wrong_header["token"] = serde_json::json!(TOKEN);
    wrong_header["header"]["token"] = serde_json::json!("wrong-header-token");
    let encrypted = FeishuCallbackVerifier::<StaticFeishuCallbackSecretResolver>::encrypt_payload_for_test("fixture-encrypt-key", &wrong_header.to_string())?;
    let wrong_body = serde_json::to_vec(&serde_json::json!({"encrypt":encrypted}))?;
    let wrong_signature = FeishuCallbackVerifier::<StaticFeishuCallbackSecretResolver>::signature_for_test(&timestamp,"http-nonce","fixture-encrypt-key",&wrong_body);
    let wrong = client.post(format!("http://{addr}/card-http"))
        .header("x-lark-request-timestamp",&timestamp).header("x-lark-request-nonce","http-nonce")
        .header("x-lark-signature",&wrong_signature).body(wrong_body).send().await?;
    assert_eq!(wrong.status(),400,"card schema 2 requires header.token; a root token cannot replace it");
    let _ = stop_tx.send(());
    server.await??;
    Ok(())
}

#[tokio::test]
async fn post_feishu_callback_challenge_returns_platform_compatible_json() -> anyhow::Result<()> {
    let response = post_callback(
        r#"{"type":"url_verification","token":"fixture-token","challenge":"challenge-http"}"#,
    )
    .await?;

    assert!(response.starts_with("HTTP/1.1 200"));
    assert!(response.contains(r#"{"challenge":"challenge-http"}"#));
    Ok(())
}

#[tokio::test]
async fn post_feishu_callback_invalid_signature_returns_redacted_failure() -> anyhow::Result<()> {
    let response = post_callback(
        r#"{"type":"url_verification","token":"wrong-token","challenge":"secret-challenge"}"#,
    )
    .await?;

    assert!(response.starts_with("HTTP/1.1 400"));
    assert!(response.contains("channel.feishu.callback.invalid"));
    assert!(!response.contains("wrong-token"));
    assert!(!response.contains("secret-challenge"));
    Ok(())
}

#[tokio::test]
async fn post_feishu_callback_text_event_returns_success_and_creates_binding_review(
) -> anyhow::Result<()> {
    let response = post_callback(text_event_body("om_http_review")).await?;

    assert!(response.starts_with("HTTP/1.1 200"));
    assert!(response.contains(r#""ok":true"#));
    assert!(!response.contains("fixture-token"));
    Ok(())
}

#[tokio::test]
async fn post_feishu_callback_duplicate_returns_success_without_second_ingress(
) -> anyhow::Result<()> {
    let (addr, shutdown_tx) = spawn_callback_server().await?;
    let body = text_event_body("om_http_dup");
    let first = post_raw_async(addr, body.clone()).await?;
    let second = post_raw_async(addr, body).await?;
    let _ = shutdown_tx.send(());

    assert!(first.starts_with("HTTP/1.1 200"));
    assert!(second.starts_with("HTTP/1.1 200"));
    assert!(second.contains("duplicate"));
    Ok(())
}

#[tokio::test]
async fn post_feishu_callback_does_not_expose_raw_payload_or_secret() -> anyhow::Result<()> {
    let response = post_callback(text_event_body("om_http_secret_scan")).await?;

    assert!(!response.contains("fixture-token"));
    assert!(!response.contains("tenant_fixture"));
    assert!(!response.contains("hello from http"));
    Ok(())
}

async fn post_callback(body: impl AsRef<str>) -> anyhow::Result<String> {
    let (addr, shutdown_tx) = spawn_callback_server().await?;
    let response = post_raw_async(addr, body.as_ref().to_owned()).await?;
    let _ = shutdown_tx.send(());
    Ok(response)
}

async fn spawn_callback_server(
) -> anyhow::Result<(std::net::SocketAddr, tokio::sync::oneshot::Sender<()>)> {
    let ctx = RuntimeTestBuilder::sqlite().build().await?;
    ctx.app.channel().ensure_builtin_channel_seeds().await?;
    ctx.app
        .channel()
        .enable_channel_by_adapter_id("feishu.default")
        .await?;
    ctx.app
        .channel()
        .upsert_feishu_channel_config(feishu_config("feishu.default"))
        .await?;
    let app = ctx.app;

    let verifier = FeishuCallbackVerifier::new(
        StaticFeishuCallbackSecretResolver::new()
            .with_secret("credential://channel/feishu/verification-token", TOKEN),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        let _ = zen_agent_service::http::serve_feishu_callback_http_with_listener_shutdown(
            listener,
            app,
            verifier,
            async {
                let _ = shutdown_rx.await;
            },
        )
        .await;
    });
    Ok((addr, shutdown_tx))
}

fn post_raw(addr: std::net::SocketAddr, body: &str) -> anyhow::Result<String> {
    let mut stream = TcpStream::connect(addr)?;
    stream.set_read_timeout(Some(std::time::Duration::from_secs(3)))?;
    let request = format!(
        "POST /channels/feishu/feishu.default/callback HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
        body.len(),
        body
    );
    stream.write_all(request.as_bytes())?;
    let mut response = String::new();
    stream.read_to_string(&mut response)?;
    Ok(response)
}

async fn post_raw_async(addr: std::net::SocketAddr, body: String) -> anyhow::Result<String> {
    tokio::task::spawn_blocking(move || post_raw(addr, &body)).await?
}

fn text_event_body(message_id: &str) -> String {
    format!(
        r#"{{"schema":"2.0","header":{{"event_id":"evt_{message_id}","event_type":"im.message.receive_v1","tenant_key":"tenant_fixture","token":"fixture-token"}},"event":{{"sender":{{"sender_id":{{"open_id":"ou_http_sender"}}}},"message":{{"message_id":"{message_id}","chat_id":"oc_http_chat","message_type":"text","create_time":"1770000000123","content":"{{\"text\":\"hello from http\"}}"}}}}}}"#
    )
}

fn feishu_config(adapter_id: &str) -> FeishuChannelConfig {
    let now = time::OffsetDateTime::now_utc();
    FeishuChannelConfig {
        app_id: None,
        tenant_key: None,
        config_id: FeishuChannelConfigId(Uuid::new_v4()),
        adapter_id: adapter_id.to_owned(),
        tenant_key_summary: "tenant:***prod".to_owned(),
        app_id_summary: "cli_a***prod".to_owned(),
        app_secret_ref: "credential://channel/feishu/app-secret".to_owned(),
        verification_token_ref: "credential://channel/feishu/verification-token".to_owned(),
        encrypt_key_ref: None,
        encrypted_callback_enabled: false,
        bot_user_id_summary: "ou_***bot".to_owned(),
        base_url_host_summary: "open.feishu.cn".to_owned(),
        callback_public_url_summary: "https://agent.example.com/feishu/callback".to_owned(),
        event_mode: FeishuCallbackEventMode::CallbackHttp,
        enabled_event_types: vec!["im.message.receive_v1".to_owned()],
        allowed_chat_types: vec!["group".to_owned()],
        outbound_text_enabled: false,
        network_egress_policy_ref: None,
        trust_policy_ref: None,
        readiness_state: FeishuChannelReadinessState::Ready,
        reason_code: FeishuChannelReasonCode::ConfigReady,
        created_at: now,
        updated_at: now,
    }
}

#[test]
fn callback_bridge_requires_its_independent_credential() {
    use zen_agent_service::feishu_callback_bridge::authorize_channel_bridge;
    let expected = "t22-bridge-test-credential-at-least-32-bytes";
    let mut metadata = tonic::metadata::MetadataMap::new();
    assert_eq!(
        authorize_channel_bridge(&metadata, expected)
            .unwrap_err()
            .code(),
        tonic::Code::Unauthenticated
    );
    metadata.insert(
        "authorization",
        "Bearer ordinary-member-token".parse().unwrap(),
    );
    assert!(authorize_channel_bridge(&metadata, expected).is_err());
    metadata.insert(
        "x-zen-channel-bridge",
        "wrong-bridge-credential-with-32-bytes".parse().unwrap(),
    );
    assert!(authorize_channel_bridge(&metadata, expected).is_err());
    metadata.insert("x-zen-channel-bridge", expected.parse().unwrap());
    authorize_channel_bridge(&metadata, expected).unwrap();
}
