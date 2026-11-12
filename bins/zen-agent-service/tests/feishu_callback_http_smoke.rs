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
