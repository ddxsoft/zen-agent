use zen_agent_channeld::config::FeishuWebhookConfig;
use zen_agent_channeld::feishu_webhook::{
    build_forward_feishu_callback_request, feishu_webhook_router, forward_feishu_webhook_once,
    FeishuCallbackForwarder, FeishuWebhookHeaders, CHANNELD_FEISHU_WEBHOOK_REDACTION_MARKER,
};
use zen_agent_proto::control::{ForwardFeishuCallbackReply, ForwardFeishuCallbackRequest};

#[tokio::test]
async fn v024_t43_received_time_is_actual_http_arrival() -> anyhow::Result<()> {
    use std::sync::{Arc, Mutex};
    use tower::ServiceExt;
    struct Capture(Arc<Mutex<Vec<ForwardFeishuCallbackRequest>>>);
    #[async_trait::async_trait]
    impl FeishuCallbackForwarder for Capture {
        async fn forward_feishu_callback(&mut self, request: ForwardFeishuCallbackRequest) -> anyhow::Result<ForwardFeishuCallbackReply> {
            self.0.lock().unwrap().push(request);
            Ok(ForwardFeishuCallbackReply { http_status: 200, ..Default::default() })
        }
    }
    let captured = Arc::new(Mutex::new(Vec::new()));
    let config = FeishuWebhookConfig { enabled: true, listen_addr: "127.0.0.1:0".into(), adapter_id: "feishu.default".into(), path: "/callback".into() };
    let app = feishu_webhook_router(config, Capture(captured.clone()));
    let before = time::OffsetDateTime::now_utc();
    let response = app.oneshot(http::Request::post("/callback").body(axum::body::Body::from("{}"))?).await?;
    let after = time::OffsetDateTime::now_utc();
    assert_eq!(response.status(), 200);
    let requests = captured.lock().unwrap();
    let received = time::OffsetDateTime::parse(&requests[0].received_at_rfc3339, &time::format_description::well_known::Rfc3339)?;
    assert!(before <= received && received <= after, "received_at must be the actual arrival time");
    Ok(())
}

#[derive(Default)]
struct ScriptedForwarder {
    captured: Vec<ForwardFeishuCallbackRequest>,
    reply: Option<anyhow::Result<ForwardFeishuCallbackReply>>,
}

#[async_trait::async_trait]
impl FeishuCallbackForwarder for ScriptedForwarder {
    async fn forward_feishu_callback(
        &mut self,
        request: ForwardFeishuCallbackRequest,
    ) -> anyhow::Result<ForwardFeishuCallbackReply> {
        self.captured.push(request);
        self.reply
            .take()
            .unwrap_or_else(|| Ok(ForwardFeishuCallbackReply::default()))
    }
}

#[test]
fn webhook_request_builder_preserves_exact_allowlisted_headers() {
    let config = FeishuWebhookConfig {
        enabled: true,
        listen_addr: "127.0.0.1:18088".to_owned(),
        adapter_id: "feishu.ops".to_owned(),
        path: "/webhook/ops".to_owned(),
    };
    let request = build_forward_feishu_callback_request(
        &config,
        &FeishuWebhookHeaders {
            x_lark_request_timestamp: Some("1770000000".to_owned()),
            x_lark_request_nonce: Some("nonce-m4".to_owned()),
            x_lark_signature: Some("signature-m4".to_owned()),
        },
        br#"{"type":"url_verification","challenge":"CHALLENGE"}"#.to_vec(),
        "2026-07-07T00:00:00Z".to_owned(),
        "127.0.0.1".to_owned(),
    );

    assert_eq!(request.adapter_id, "feishu.ops");
    assert_eq!(request.x_lark_request_timestamp, "1770000000");
    assert_eq!(request.x_lark_request_nonce, "nonce-m4");
    assert_eq!(request.x_lark_signature, "signature-m4");
    assert_eq!(request.remote_addr_summary, "127.0.0.1");
    assert_eq!(
        request.body,
        br#"{"type":"url_verification","challenge":"CHALLENGE"}"#
    );
}

#[tokio::test]
async fn forwards_feishu_callback_envelope_to_service() {
    let config = FeishuWebhookConfig {
        enabled: true,
        listen_addr: "127.0.0.1:18088".to_owned(),
        adapter_id: "feishu.ops".to_owned(),
        path: "/webhook/ops".to_owned(),
    };
    let mut forwarder = ScriptedForwarder {
        reply: Some(Ok(ForwardFeishuCallbackReply {
            http_status: 200,
            response_body: br#"{"challenge":"OK"}"#.to_vec(),
            reason_code: "feishu.callback.challenge_accepted".to_owned(),
            receipt_id: "receipt-1".to_owned(),
            adapter_payload_hash: "sha256:redacted".to_owned(),
            redaction_marker: "redacted:feishu-callback:v1".to_owned(),
        })),
        ..Default::default()
    };

    let outcome = forward_feishu_webhook_once(
        &config,
        FeishuWebhookHeaders {
            x_lark_request_timestamp: Some("1770000000".to_owned()),
            x_lark_request_nonce: Some("nonce-m4".to_owned()),
            x_lark_signature: Some("signature-m4".to_owned()),
        },
        br#"{"type":"url_verification"}"#.to_vec(),
        "2026-07-07T00:00:00Z".to_owned(),
        "127.0.0.1".to_owned(),
        &mut forwarder,
    )
    .await;

    assert_eq!(outcome.http_status, 200);
    assert_eq!(outcome.response_body, br#"{"challenge":"OK"}"#);
    assert_eq!(forwarder.captured.len(), 1);
    assert_eq!(forwarder.captured[0].adapter_id, "feishu.ops");
    assert_eq!(
        outcome.redaction_marker,
        CHANNELD_FEISHU_WEBHOOK_REDACTION_MARKER
    );
}

#[tokio::test]
async fn returns_unavailable_when_service_bridge_fails() {
    let config = FeishuWebhookConfig {
        enabled: true,
        listen_addr: "127.0.0.1:18088".to_owned(),
        adapter_id: "feishu.ops".to_owned(),
        path: "/webhook/ops".to_owned(),
    };
    let mut forwarder = ScriptedForwarder {
        reply: Some(Err(anyhow::anyhow!("transport error: connection refused"))),
        ..Default::default()
    };

    let outcome = forward_feishu_webhook_once(
        &config,
        FeishuWebhookHeaders::default(),
        br#"{"type":"event_callback"}"#.to_vec(),
        "2026-07-07T00:00:00Z".to_owned(),
        "127.0.0.1".to_owned(),
        &mut forwarder,
    )
    .await;

    assert_eq!(outcome.http_status, 503);
    assert!(outcome.retryable);
    assert_eq!(outcome.reason_code, "channeld.service.unavailable");
    let rendered = serde_json::to_string(&outcome).expect("outcome json");
    for forbidden in [
        "app_secret",
        "verification_token",
        "encrypt_key",
        "tenant_access_token",
        "Bearer ",
        "raw_payload",
        "raw_response",
    ] {
        assert!(!rendered.contains(forbidden));
    }
}

#[tokio::test]
async fn feishu_http_router_returns_service_reply_body() -> anyhow::Result<()> {
    use axum::body::Body;
    use http::{Request, StatusCode};
    use tower::ServiceExt;

    let config = FeishuWebhookConfig {
        enabled: true,
        listen_addr: "127.0.0.1:18088".to_owned(),
        adapter_id: "feishu.ops".to_owned(),
        path: "/webhook/ops".to_owned(),
    };
    let forwarder = ScriptedForwarder {
        reply: Some(Ok(ForwardFeishuCallbackReply {
            http_status: 200,
            response_body: br#"{"challenge":"OK"}"#.to_vec(),
            reason_code: "feishu.callback.challenge_accepted".to_owned(),
            receipt_id: "receipt-1".to_owned(),
            adapter_payload_hash: "sha256:redacted".to_owned(),
            redaction_marker: "redacted:feishu-callback:v1".to_owned(),
        })),
        ..Default::default()
    };
    let app = feishu_webhook_router(config, forwarder);

    let response = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/webhook/ops")
                .header("x-lark-request-timestamp", "1770000000")
                .header("x-lark-request-nonce", "nonce-m4")
                .header("x-lark-signature", "signature-m4")
                .body(Body::from(r#"{"type":"url_verification"}"#))?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    Ok(())
}
